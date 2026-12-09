use lopdf::{
    Dictionary, Document, IncrementalDocument, Object, Stream,
    content::{Content, Operation},
};
use resvg::tiny_skia::{Point, Transform};
use std::collections::BTreeSet;

pub(super) fn write(
    bytes: &[u8],
    page: i32,
    selected: &BTreeSet<usize>,
    origins: &[Option<Point>],
    transform: Transform,
) -> Option<Vec<u8>> {
    let document = Document::load_mem(bytes).ok()?;
    if document.is_encrypted() || document.was_encrypted() || document.xref_recovery.is_some() {
        return None;
    }
    let page_id = *document.get_pages().get(&(page as u32 + 1))?;
    let source = document
        .get_page_content_with_limit(page_id, 16 * 1024 * 1024)
        .ok()?;
    let content = Content::decode(&source).ok()?;
    let operations: &[Operation] = content.operations.as_ref();
    let mut changes = Vec::new();
    let mut graphics = Vec::new();
    let mut ctm = Transform::identity();
    let mut line = Transform::identity();
    let mut leading = 0.0;
    let mut rise = 0.0;
    let mut in_text = false;
    let mut at_line_start = false;
    let mut reanchor = false;
    let mut ordinal = 0;
    for (index, operation) in operations.iter().enumerate() {
        let operator = operation.operator.as_str();
        let number = |n| {
            operation
                .operands
                .get(n)
                .and_then(|value: &Object| value.as_float().ok())
                .filter(|value| value.is_finite())
        };
        match operator {
            "q" if !in_text => graphics.push((ctm, leading, rise)),
            "Q" if !in_text => (ctm, leading, rise) = graphics.pop()?,
            "cm" if !in_text => ctm = ctm.pre_concat(matrix(operation)?),
            "q" | "Q" | "cm" => return None,
            "BT" => {
                in_text = true;
                line = Transform::identity();
                at_line_start = true;
                reanchor = false;
            }
            "ET" => in_text = false,
            "TL" => leading = number(0)?,
            "Ts" => rise = number(0)?,
            "Tm" => {
                line = matrix(operation)?;
                at_line_start = true;
                reanchor = false;
            }
            "Td" | "TD" => {
                let (x, y) = (number(0)?, number(1)?);
                if operator == "TD" {
                    leading = -y;
                }
                line = line.pre_translate(x, y);
                at_line_start = true;
                reanchor = false;
            }
            "T*" => {
                line = line.pre_translate(0.0, -leading);
                at_line_start = true;
                reanchor = false;
            }
            "Tj" | "TJ" | "'" | "\"" => {
                if matches!(operator, "'" | "\"") {
                    line = line.pre_translate(0.0, -leading);
                    at_line_start = true;
                    reanchor = false;
                }
                let moving = selected.contains(&ordinal);
                if moving || reanchor {
                    if !in_text {
                        return None;
                    }
                    let inverse = ctm.invert()?;
                    let mut start = line;
                    if !at_line_start {
                        // Consecutive shows advance the text position using font metrics.
                        // PDFium exposes that position with text rise and initial TJ spacing applied.
                        let mut origin = origins.get(ordinal).copied().flatten()?;
                        inverse.map_point(&mut origin);
                        start.tx = origin.x - rise * line.kx;
                        start.ty = origin.y - rise * line.sy;
                    }
                    if moving {
                        start = inverse
                            .pre_concat(transform)
                            .pre_concat(ctm)
                            .pre_concat(start);
                    }
                    changes.push((index, replacement(operation, line, start, !at_line_start)?));
                    reanchor = true;
                }
                ordinal += 1;
                at_line_start = false;
            }
            _ => {}
        }
    }
    // PDFium exposes visible page objects, while PDF streams can also contain empty text shows.
    // If the order cannot be corroborated, leave the stream alone.
    if ordinal != origins.len() || changes.is_empty() {
        return None;
    }
    let mut changes = changes.into_iter().peekable();
    let mut edited = Vec::with_capacity(operations.len());
    for (index, operation) in operations.iter().enumerate() {
        if changes.peek().is_some_and(|(target, _)| *target == index) {
            edited.extend(changes.next()?.1);
        } else {
            edited.push(operation.clone());
        }
    }
    let content = Content { operations: edited }.encode().ok()?;
    let mut output = IncrementalDocument::create_from(bytes.to_vec(), document);
    output.opt_clone_object_to_new_document(page_id).ok()?;
    let mut stream = Stream::new(Dictionary::new(), content);
    stream.compress().ok()?;
    let contents_id = output.new_document.add_object(stream);
    output
        .new_document
        .get_object_mut(page_id)
        .ok()?
        .as_dict_mut()
        .ok()?
        .set("Contents", Object::Reference(contents_id));
    let mut saved = Vec::new();
    output.save_to(&mut saved).ok()?;
    Some(saved)
}

fn matrix(operation: &Operation) -> Option<Transform> {
    let [a, b, c, d, e, f] = operation.operands.as_slice() else {
        return None;
    };
    let value = |value: &Object| value.as_float().ok().filter(|value| value.is_finite());
    Some(Transform::from_row(
        value(a)?,
        value(b)?,
        value(c)?,
        value(d)?,
        value(e)?,
        value(f)?,
    ))
}

fn replacement(
    operation: &Operation,
    line: Transform,
    start: Transform,
    from_glyph_origin: bool,
) -> Option<Vec<Operation>> {
    let tm = |transform: Transform| {
        let values = [
            transform.sx,
            transform.ky,
            transform.kx,
            transform.sy,
            transform.tx,
            transform.ty,
        ];
        values
            .iter()
            .all(|value| value.is_finite())
            .then(|| Operation::new("Tm", values.map(Object::from).into()))
    };
    let mut operations = Vec::new();
    let text = match (operation.operator.as_str(), operation.operands.as_slice()) {
        ("'", [string]) => Operation::new("Tj", vec![string.clone()]),
        ("\"", [word, character, string]) => {
            operations.push(Operation::new("Tw", vec![word.clone()]));
            operations.push(Operation::new("Tc", vec![character.clone()]));
            Operation::new("Tj", vec![string.clone()])
        }
        ("TJ", [Object::Array(parts)]) if from_glyph_origin => {
            let first = parts
                .iter()
                .position(|part| part.as_str().is_ok_and(|bytes| !bytes.is_empty()))?;
            Operation::new("TJ", vec![Object::Array(parts[first..].to_vec())])
        }
        ("Tj" | "TJ", _) => operation.clone(),
        _ => return None,
    };
    operations.extend([tm(start)?, text, tm(line)?]);
    Some(operations)
}
