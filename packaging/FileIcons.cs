// Build-time generator for Windows Explorer. Resource IDs are stable, independent
// of the order in which extensions appear in file_types.txt.
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.IO;

internal static class FileIcons
{
    private static readonly int[] Sizes = { 16, 20, 24, 32, 40, 48, 64, 96, 256 };

    private static void Main(string[] args)
    {
        Marks = Array.ConvertAll(File.ReadAllLines(Path.Combine(args[0], "file_marks.txt")), row => row.Split(' '));
        var ids = new HashSet<int> { 101 }; // Maker's own icon
        var extensions = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        using (var rc = File.CreateText(Path.Combine(args[0], "file_types.rc")))
        foreach (var line in File.ReadLines("packaging/file_types.txt"))
        {
            var fields = line.Split(' ');
            int id = int.Parse(fields[0]);
            if (id < 1 || id > 65535 || !ids.Add(id))
                throw new InvalidDataException("Invalid icon ID: " + line);
            for (int i = 1; i < fields.Length; i++)
                if (fields[i].Length == 0 || !extensions.Add(fields[i]))
                    throw new InvalidDataException("Invalid file extension: " + line);

            string name = "type-" + id + ".ico";
            WriteIcon(Path.Combine(args[0], name), fields[1]);
            rc.WriteLine("{0} ICON \"{1}\"", id, name);
        }
    }

    // Each directory entry points to a PNG at its native size. 256 is encoded as 0.
    private static void WriteIcon(string path, string extension)
    {
        using (var output = new BinaryWriter(File.Create(path)))
        {
            output.Write((ushort)0);
            output.Write((ushort)1);
            output.Write((ushort)Sizes.Length);
            int offset = 6 + Sizes.Length * 16;
            foreach (int size in Sizes)
            using (var image = new Bitmap(size, size))
            using (var png = new MemoryStream())
            {
                using (var g = Graphics.FromImage(image))
                    Draw(g, size, extension);
                image.Save(png, ImageFormat.Png);
                output.Write((byte)size);
                output.Write((byte)size);
                output.Write((ushort)0);
                output.Write((ushort)1);
                output.Write((ushort)32);
                output.Write((int)png.Length);
                output.Write(offset);
                long next = output.BaseStream.Position;
                output.BaseStream.Position = offset;
                png.WriteTo(output.BaseStream);
                offset += (int)png.Length;
                output.BaseStream.Position = next;
            }
        }
    }

    private static string[][] Marks;

    // Explorer icons share transparent backgrounds in light and dark modes.
    // Use midtones so the file list's colored characters work on either.
    private static Color Accent(string ext, out string mark)
    {
        mark = ext;
        switch (ext)
        {
            case "rs": mark = "rust"; return Color.FromArgb(222, 112, 51);
            case "jsx": mark = "component"; return Color.FromArgb(28, 157, 114);
            case "tsx": mark = "component"; return Color.FromArgb(58, 142, 219);
            case "md": case "ts": case "py": case "ps1": return Color.FromArgb(58, 142, 219);
            case "js": case "json": case "yaml": case "toml": case "lock": return Color.FromArgb(203, 143, 29);
            case "pdf": case "rb": case "java": return Color.FromArgb(214, 75, 93);
            case "html": case "css": case "scss": case "less": case "xml": return Color.FromArgb(213, 103, 75);
            case "cs": case "php": case "sql": case "cpp": case "c": case "hpp": case "h":
                return Color.FromArgb(159, 104, 209);
            case "sh": case "go": case "csv": case "diff": return Color.FromArgb(28, 157, 114);
            case "png": case "jpg": case "webp": case "gif": case "bmp": case "ico": case "svg":
                mark = "image"; return Color.FromArgb(61, 163, 151);
            case "mp3": case "wav": case "m4a": case "aac": case "wma": case "flac": case "sound":
                mark = "audio"; return Color.FromArgb(159, 104, 209);
            case "mp4": case "mov": case "wmv": case "avi": case "mkv": case "webm":
            case "mpg": case "m2ts": case "3gp":
                mark = "video"; return Color.FromArgb(28, 157, 114);
            default: return Color.FromArgb(112, 139, 169);
        }
    }

    private static void DrawLabel(Graphics g, Brush ink, string text, float width, float height)
    {
        using (var glyph = new GraphicsPath())
        using (var font = new FontFamily("Segoe UI"))
        using (var format = StringFormat.GenericTypographic)
        {
            glyph.AddString(text, font, (int)FontStyle.Bold, 100, Point.Empty, format);
            var box = glyph.GetBounds();
            width = Math.Min(width, height * box.Width / box.Height);
            g.TranslateTransform(-width / 2, -height / 2);
            g.ScaleTransform(width / box.Width, height / box.Height);
            g.TranslateTransform(-box.X, -box.Y);
            g.FillPath(ink, glyph);
        }
    }

    private static void Draw(Graphics g, int size, string ext)
    {
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.PixelOffsetMode = PixelOffsetMode.Half;
        string mark;
        var color = Accent(ext, out mark);
        bool pixel = mark == "rust" || mark == "image";
        float grid = pixel ? 18 : 24;
        float scale = size / grid;
        g.ScaleTransform(scale, scale);
        using (var accent = new SolidBrush(color))
        using (var pen = new Pen(color, Math.Max(1.8f, 1.5f / scale)))
        {
            pen.LineJoin = LineJoin.Round;
            pen.StartCap = pen.EndCap = LineCap.Round;
            string label = null;
            bool symbol = false;
            foreach (var row in Marks)
            {
                if (row[0] != mark) continue;
                if (row[1] == "label") { label = row[2]; break; }
                symbol = true;
                var v = new float[row.Length - 2];
                for (int i = 0; i < v.Length; i++)
                    v[i] = float.Parse(row[i + 2], System.Globalization.CultureInfo.InvariantCulture);
                switch (row[1])
                {
                    case "clear":
                        g.CompositingMode = CompositingMode.SourceCopy;
                        g.FillRectangle(Brushes.Transparent, v[0], v[1], v[2], v[3]);
                        g.CompositingMode = CompositingMode.SourceOver;
                        break;
                    case "rect": g.FillRectangle(accent, v[0], v[1], v[2], v[3]); break;
                    case "ellipse": g.DrawEllipse(pen, v[0], v[1], v[2], v[3]); break;
                    case "path":
                        var points = new PointF[v.Length / 2];
                        for (int i = 0; i < points.Length; i++)
                            points[i] = new PointF(v[i * 2], v[i * 2 + 1]);
                        g.DrawLines(pen, points);
                        break;
                }
            }
            g.TranslateTransform(grid / 2, grid / 2);
            if (mark == "rust") DrawLabel(g, accent, "R", 6, 6);
            if (symbol) return;
            if (label == null)
            {
                switch (ext)
                {
                    case "cpp": label = "C++"; break;
                    case "hpp": label = "H++"; break;
                    case "cs": label = "C#"; break;
                    default: label = ext.ToUpperInvariant(); break;
                }
            }
            DrawLabel(g, accent, label, 23, label.Length <= 2 ? 14 : 12);
        }
    }
}
