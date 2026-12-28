$ErrorActionPreference = 'Stop'
Add-Type -ReferencedAssemblies System.Drawing,System.Windows.Forms -TypeDefinition @'
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Drawing.Drawing2D;
using System.Runtime.InteropServices;
using System.Windows.Forms;

// The worker starts a private STA. Never display the captured pixels in the clipboard or a temp file.
public sealed class RegionPicker : Form {
    [DllImport("user32.dll")]
    static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    readonly Bitmap picture;
    readonly string[] labels;
    readonly Color[] ink;
    readonly float[] dimensions;
    int band, pad, border, minimum, gap;
    int keyHeight, keyPad, radius, shadow;
    Font mono, body, keyFont;
    readonly Rectangle desktop;
    Rectangle picked, result;
    Point? anchor;
    Point tip;

    // Client coordinates already match physical pixels in the virtual desktop bitmap.
    public static Rectangle Crop(Size image, Point a, Point b, int min) {
        var bounds = new Rectangle(Point.Empty,image);
        var rect = Rectangle.Intersect(bounds, Rectangle.FromLTRB(
            Math.Min(a.X,b.X), Math.Min(a.Y,b.Y), Math.Max(a.X,b.X), Math.Max(a.Y,b.Y)));
        return rect.Width < min || rect.Height < min ? Rectangle.Empty : rect;
    }

    RegionPicker(Rectangle bounds, Bitmap image, string[] words, string[] colors, float[] dimensions) {
        picture = image;
        this.dimensions = dimensions;
        labels = words;
        ink = Array.ConvertAll(colors, ColorTranslator.FromHtml);
        ink[4] = Color.FromArgb((int)dimensions[12],ink[4]);
        ink[6] = Color.FromArgb((int)Math.Round(dimensions[6]*255),ink[6]);
        DoubleBuffered = true;
        ResizeRedraw = true;
        AutoScaleMode = AutoScaleMode.None;
        StartPosition = FormStartPosition.Manual;
        desktop = bounds;
        FormBorderStyle = FormBorderStyle.None;
        ShowInTaskbar = false;
        TopMost = true;
        Cursor = Cursors.Cross;
        MaximumSize = bounds.Size;
        Bounds = bounds;
        BackColor = ink[0];
        Text = Application.ProductName;
        using (Graphics graphics = CreateGraphics()) ApplyDpi(graphics.DpiX);
    }
    public static int ToPixels(float value, float dpi) {
        return Math.Max(1,(int)Math.Round(value*dpi/96));
    }
    void ApplyDpi(float dpi) {
        int[] px = Array.ConvertAll(dimensions, v => ToPixels(v,dpi));
        band=px[0]; pad=px[1]; border=px[2]; minimum=px[3]; gap=px[4];
        keyHeight=px[7]; keyPad=px[8]; radius=px[10]; shadow=px[11];
        if (keyFont!=null) keyFont.Dispose();
        keyFont = new Font(FontFamily.GenericMonospace,px[9],GraphicsUnit.Pixel);
        if (body!=null) body.Dispose();
        if (mono!=null) mono.Dispose();
        body = new Font(SystemFonts.MessageBoxFont.FontFamily,px[5],GraphicsUnit.Pixel);
        mono = new Font(FontFamily.GenericMonospace,px[5],GraphicsUnit.Pixel);

        ResetStage();
    }
    void ResetStage() {
        anchor=null;
        picked=Rectangle.Empty;
        if (Capture) Capture=false;
        Invalidate();
    }
    protected override void OnShown(EventArgs e) {
        base.OnShown(e);
        Bounds = desktop;
        if (Bounds != desktop || ClientSize != picture.Size)
            throw new InvalidOperationException("Cannot align capture overlay with the virtual screen");
        Activate();
    }
    protected override void WndProc(ref Message msg) {
        const int WM_DPICHANGED = 0x02e0, WM_DISPLAYCHANGE = 0x007e;
        if (Visible && (msg.Msg == WM_DISPLAYCHANGE || msg.Msg == WM_DPICHANGED)) {
            DialogResult = DialogResult.Cancel;
            return;
        }
        base.WndProc(ref msg);
    }
    protected override void OnMouseCaptureChanged(EventArgs e) {
        base.OnMouseCaptureChanged(e);
        if (!Capture && anchor.HasValue) ResetStage();
    }
    void UpdatePick(Point point) {
        tip = point;
        if (!anchor.HasValue) return;
        picked = Crop(picture.Size,anchor.Value,tip,minimum);
        Invalidate();
    }
    protected override void OnMouseDown(MouseEventArgs e) {
        if (DialogResult!=DialogResult.None || e.Button!=MouseButtons.Left) return;
        Capture=true;
        anchor=e.Location;
        UpdatePick(e.Location);
    }
    protected override void OnMouseMove(MouseEventArgs e) {
        UpdatePick(e.Location);
    }
    protected override void OnMouseUp(MouseEventArgs e) {
        if (!anchor.HasValue || e.Button!=MouseButtons.Left) return;
        UpdatePick(e.Location);
        anchor=null;
        result = picked;
        DialogResult = result.IsEmpty ? DialogResult.Cancel : DialogResult.OK;
    }
    protected override bool ProcessCmdKey(ref Message msg, Keys key) {
        if (key!=Keys.Escape) return base.ProcessCmdKey(ref msg,key);
        ResetStage();
        DialogResult=DialogResult.Cancel;
        return true;
    }
    void Keycap(Graphics g, Rectangle box, Color color) {
        int d=radius*2;
        using (var path=new GraphicsPath())
        using (var brush=new SolidBrush(color)) {
            path.AddArc(box.Left,box.Top,d,d,180,90);
            path.AddArc(box.Right-d,box.Top,d,d,270,90);
            path.AddArc(box.Right-d,box.Bottom-d,d,d,0,90);
            path.AddArc(box.Left,box.Bottom-d,d,d,90,90);
            path.CloseFigure();
            g.FillPath(brush,path);
        }
    }
    protected override void OnPaint(PaintEventArgs e) {
        Graphics g=e.Graphics;
        g.DrawImageUnscaled(picture,Point.Empty);
        bool drag=anchor.HasValue && !picked.IsEmpty;
        var save=g.Save();
        if (drag) g.ExcludeClip(picked);
        using (var shade=new SolidBrush(ink[6])) g.FillRectangle(shade,ClientRectangle);
        if (drag) {
            using (var light=new SolidBrush(ink[7])) g.FillRectangle(light,Rectangle.Inflate(picked,border*2,border*2));
            using (var dark=new SolidBrush(ink[8])) g.FillRectangle(dark,Rectangle.Inflate(picked,border,border));
        }
        g.Restore(save);
        // Keep the hint outside the selection. Every pixel, including the hint, is draggable.
        var screen = Screen.FromPoint(Cursor.Position).Bounds;
        screen.Offset(-desktop.X,-desktop.Y);
        var hint = new Rectangle(screen.X,screen.Y,screen.Width,band);
        if (hint.IntersectsWith(picked)) hint.Y = screen.Bottom-band;
        if (hint.IntersectsWith(picked)) return;
        g.TranslateTransform(hint.X,hint.Y);
        int w=hint.Width;
        using (var bg=new SolidBrush(ink[1])) g.FillRectangle(bg,0,0,w,band);
        using (var rule=new SolidBrush(ink[4])) g.FillRectangle(rule,0,band-border,w,border);
        var flags=TextFormatFlags.SingleLine|TextFormatFlags.VerticalCenter|TextFormatFlags.NoPrefix|TextFormatFlags.NoPadding;
        int width=TextRenderer.MeasureText(g,labels[2],body,Size.Empty,flags).Width;
        int x=w-pad-width;
        TextRenderer.DrawText(g,labels[2],body,new Rectangle(x,0,width,band),ink[3],flags);
        width=Math.Max(keyHeight,TextRenderer.MeasureText(g,"Esc",keyFont,Size.Empty,flags).Width+2*keyPad);
        x-=pad+width;
        var key=new Rectangle(x,(band-keyHeight)/2,width,keyHeight);
        Keycap(g,key,ink[10]);
        key.Inflate(-border,-border);
        key.Height-=shadow;
        Keycap(g,key,ink[9]);
        TextRenderer.DrawText(g,"Esc",keyFont,key,ink[11],flags|TextFormatFlags.HorizontalCenter);
        x-=gap;
        if (drag) {
            string size=picked.Width+" \u00d7 "+picked.Height;
            width=TextRenderer.MeasureText(g,size,mono,Size.Empty,flags).Width;
            x-=width;
            TextRenderer.DrawText(g,size,mono,new Rectangle(x,0,width,band),ink[2],flags);
            x-=gap;
        }
        if(x>pad) TextRenderer.DrawText(g,labels[drag?1:0],body,new Rectangle(pad,0,x-pad,band),ink[2],flags|TextFormatFlags.EndEllipsis);
    }
    protected override void Dispose(bool disposing) {
        if(disposing && keyFont!=null) keyFont.Dispose();
        if(disposing && body!=null) body.Dispose();
        if(disposing && mono!=null) mono.Dispose();
        base.Dispose(disposing);
    }
    public static bool Run(string path, string[] words, string[] colors, float[] dimensions) {
        SetThreadDpiAwarenessContext(new IntPtr(-4));
        var bounds=SystemInformation.VirtualScreen;
        using(var image=new Bitmap(bounds.Width,bounds.Height,PixelFormat.Format32bppRgb)) {
            using(var g=Graphics.FromImage(image)) g.CopyFromScreen(bounds.Location,Point.Empty,bounds.Size);
            using(var form=new RegionPicker(bounds,image,words,colors,dimensions)) {
                if (form.ShowDialog()!=DialogResult.OK) return false;
                using(var crop=image.Clone(form.result,image.PixelFormat)) crop.Save(path,ImageFormat.Png);
                return true;
            }
        }
    }
}
'@
$style = $env:TASTY_CAPTURE_STYLE | ConvertFrom-Json
if (![RegionPicker]::Run($env:TASTY_CAPTURE_PATH, $style.words, $style.colors, $style.dimensions)) { exit 20 }
