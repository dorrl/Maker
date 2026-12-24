use super::*;

#[test]
fn empty_video_opens_an_editor_and_saves_an_image_clip() -> io::Result<()> {
    let _ole = Ole::init()?;
    let class = "MakerVideoEditTestOwner";
    setup(class, window_proc)?;
    chrome::register()?;
    terminal::register()?;
    let window = main_window(class)?;
    let mut app = App::new(window)?;
    app.detached = true;
    let root = std::env::temp_dir().join(format!("maker-video-edit-window-{}", std::process::id()));
    fs::create_dir(&root)?;
    let source = root.join("blank.mp4");
    let still = root.join("input.png");
    fs::write(&source, [])?;
    image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 120, 0, 255]))
        .save(&still)
        .map_err(io::Error::other)?;
    app.root = Some(root.clone());
    app.open_path(&source)?;
    let index = app.active.unwrap();
    let document = app.documents[index].editor;
    app.open_video_editor(index)?;
    app.insert_video_asset(document, &still, false)?;
    let asset = with_editor(|editor| {
        assert!(is_shown(editor.window) && is_shown(editor.controls.timeline));
        assert!(editor.composed.is_some());
        assert_eq!(editor.project.clips.len(), 1);
        assert_eq!(editor.assets[0].as_ref().unwrap().width(), 8);
        let Kind::Image { asset } = &editor.project.clips[0].kind else {
            panic!("image clip")
        };
        editor.store.asset(asset)
    })
    .unwrap();
    let store = Store::new(Some(&root), &source);
    assert_eq!(store.load()?.clips[0].end, 3.0);
    assert!(asset.is_file());
    let invalid = root.join("broken.png");
    fs::write(&invalid, b"not a PNG")?;
    assert!(app.insert_video_asset(document, &invalid, false).is_err());
    assert_eq!(store.load()?.clips.len(), 1);
    assert_eq!(fs::read_dir(store.0.join("assets"))?.count(), 1);

    close_for(document);
    let preview = store.0.join("preview.mp4");
    fs::write(&preview, [])?;
    app.open_path(&preview)?;
    app.open_video_editor(app.active.unwrap())?;
    with_editor(|editor| {
        assert_eq!(editor.source, source);
        assert_eq!(editor.document, document);
        assert_eq!(editor.project.clips.len(), 1);
    })
    .unwrap();
    close_for(document);
    drop(app);
    unsafe { DestroyWindow(window) };
    fs::remove_file(preview)?;
    fs::remove_file(asset)?;
    fs::remove_dir(store.0.join("assets"))?;
    fs::remove_file(store.0.join("project.json"))?;
    fs::remove_dir(store.0)?;
    fs::remove_dir(root.join(".maker/video"))?;
    fs::remove_dir(root.join(".maker"))?;
    fs::remove_file(still)?;
    fs::remove_file(invalid)?;
    fs::remove_file(source)?;
    fs::remove_dir(root)
}

#[test]
fn project_uses_curve_and_follows_source_rename() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("maker-video-project-{}", std::process::id()));
    fs::create_dir(&root)?;
    let source = root.join("before.mp4");
    let target = root.join("after.mp4");
    fs::write(&source, [])?;
    let mut project = Project::default();
    let mut clip = Clip::new(
        1.0,
        "Image".into(),
        Kind::Image {
            asset: "a.png".into(),
        },
    );
    clip.keys[0].outgoing = [0.0, -1.0];
    clip.keys.push(Key::new(
        2.0,
        Pose {
            x: 0.9,
            width: 0.6,
            angle: 90.0,
            ..Pose::default()
        },
    ));
    let middle = clip.pose(2.0);
    assert!(middle.y < 0.5);
    assert!((middle.x - 0.7).abs() < 0.001);
    assert_eq!(middle.angle, 45.0);
    project.clips.push(clip);
    let store = Store::new(Some(&root), &source);
    assert!(store.0.starts_with(root.join(".maker/video")));
    store.save(&project)?;
    rename(Some(&root), &source, &target, || {
        move_path(&source, &target)
    })?;
    assert!(!store.0.exists());
    let updated = Store::new(Some(&root), &target);
    assert_eq!(updated.load()?.clips[0].pose(2.0).angle, 45.0);
    fs::remove_file(target)?;
    fs::remove_file(updated.0.join("project.json"))?;
    fs::remove_dir(updated.0)?;
    fs::remove_dir(root.join(".maker/video"))?;
    fs::remove_dir(root.join(".maker"))?;
    fs::remove_dir(root)
}

#[test]
#[ignore = "requires ffmpeg and ffprobe on PATH"]
fn exports_composited_frames_speed_effects_and_audio() -> io::Result<()> {
    use std::process::Command;
    let root = std::env::temp_dir().join(format!("maker-video-export-{}", std::process::id()));
    fs::create_dir_all(&root)?;
    let source = root.join("source.mp4");
    let dest = root.join("edited.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=64x48:r=30:d=1",
            "-itsoffset",
            "0.2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-c:v",
            "libx264",
            "-c:a",
            "aac",
        ])
        .arg(&source)
        .status()?;
    assert!(status.success());
    let facts = render::probe(&source)?;
    assert!(facts.audio && facts.length >= 0.99);
    let store = Store::new(Some(&root), &source);
    let asset = store.add_asset("png", |file| {
        let pixels = image::RgbaImage::from_pixel(16, 16, image::Rgba([0, 255, 0, 255]));
        pixels
            .write_to(file, image::ImageFormat::Png)
            .map_err(io::Error::other)
    })?;
    let mut image = Clip::new(0.0, "Green".into(), Kind::Image { asset });
    image.end = 1.0;
    image.keys.push(Key::new(
        0.95,
        Pose {
            x: 0.65,
            angle: 180.0,
            ..Pose::default()
        },
    ));
    let tone = store.add_asset("wav", |_| Ok(()))?;
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:duration=0.6",
        ])
        .arg(store.asset(&tone))
        .status()?;
    assert!(status.success());
    let mut audio = Clip::new(
        0.1,
        "Tone".into(),
        Kind::Audio {
            asset: tone,
            offset: 0.03,
            volume: 0.8,
            fade: 0.06,
        },
    );
    audio.end = 0.7;
    let mut section = Clip::new(
        0.5,
        "Fast".into(),
        Kind::Section {
            rate: 2.0,
            effect: Effect::Gray,
        },
    );
    section.end = 1.0;
    let mut project = Project::default();
    let mut text = Clip::new(
        0.0,
        "Text".into(),
        Kind::Text {
            value: "Maker".into(),
            family: "Segoe UI".into(),
            size: 24,
            weight: 700,
            color: [255; 3],
        },
    );
    text.end = 0.4;
    text.keys[0].pose = Pose {
        x: 0.78,
        y: 0.23,
        width: 0.34,
        ..Pose::default()
    };
    project.clips = vec![image, audio, section, text];
    // Multiple sub-frame cuts must not add extra output frames or require a frame per cut.
    for index in 0..12 {
        let start = 0.22 + f64::from(index) * 0.012;
        let mut section = Clip::new(
            start,
            "Short cut".into(),
            Kind::Section {
                rate: if index % 2 == 0 { 4.0 } else { 0.5 },
                effect: Effect::None,
            },
        );
        section.end = start + 0.012;
        project.clips.push(section);
    }
    render::export(
        &source,
        facts,
        &project,
        &store,
        &dest,
        false,
        &AtomicBool::new(false),
        &AtomicU32::new(0),
    )?;
    let output = render::probe(&dest)?;
    let exact = project
        .segments(facts.length, facts.length)
        .iter()
        .map(|segment| segment.duration())
        .sum::<f64>();
    let expected = (exact * f64::from(render::FPS)).round() / f64::from(render::FPS);
    assert!(
        output.audio && (output.length - expected).abs() < 0.001,
        "expected {expected}, got {}",
        output.length
    );
    let leading_audio = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&dest)
        .args(["-map", "0:a:0", "-t", "0.08", "-f", "s16le", "pipe:1"])
        .output()?;
    assert!(leading_audio.status.success() && !leading_audio.stdout.is_empty());
    assert!(
        leading_audio
            .stdout
            .chunks_exact(2)
            .all(|sample| { i16::from_le_bytes([sample[0], sample[1]]).unsigned_abs() < 64 }),
        "delayed source audio must not be moved to the start"
    );
    let pixels = render::frame(&dest, output, 0.15, (64, 48))?;
    let offset = (24 * 64 + 32) * 4;
    assert!(
        pixels[offset + 1] > 180,
        "center {:?}",
        &pixels[offset..offset + 4]
    );
    assert!(
        pixels
            .chunks_exact(4)
            .any(|pixel| pixel[..3].iter().all(|&channel| channel > 185))
    );
    let original = render::frame(&source, facts, 0.15, (64, 48))?;
    assert!(original[offset] > 180);
    let last = render::frame(&source, facts, facts.length - 0.001, (64, 48))?;
    assert!(last[offset] > 180, "the last frame should still be visible");
    let rendered = fs::read(&dest)?;
    let cancelled = render::export(
        &source,
        facts,
        &project,
        &store,
        &dest,
        false,
        &AtomicBool::new(true),
        &AtomicU32::new(0),
    );
    assert_eq!(cancelled.unwrap_err().kind(), io::ErrorKind::Interrupted);
    assert_eq!(fs::read(&dest)?, rendered);
    for file in fs::read_dir(store.0.join("assets"))? {
        fs::remove_file(file?.path())?;
    }
    fs::remove_dir(store.0.join("assets"))?;
    fs::remove_dir(store.0)?;
    fs::remove_dir(root.join(".maker/video"))?;
    fs::remove_dir(root.join(".maker"))?;
    fs::remove_file(source)?;
    fs::remove_file(dest)?;
    fs::remove_dir(root)
}
