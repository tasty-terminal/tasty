$ErrorActionPreference = 'Stop'
Add-Type -ReferencedAssemblies System.Drawing,System.Windows.Forms -TypeDefinition @'
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Windows.Forms;
public static class CaptureDesktop {
    [DllImport("user32.dll")]
    static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    public static void Write() {
        SetThreadDpiAwarenessContext(new IntPtr(-4));
        var bounds = SystemInformation.VirtualScreen;
        using (var image = new Bitmap(bounds.Width,bounds.Height,PixelFormat.Format32bppRgb)) {
            using (var g = Graphics.FromImage(image)) g.CopyFromScreen(bounds.Location,Point.Empty,bounds.Size);
            using (var buffer = new System.IO.MemoryStream()) {
                image.Save(buffer,ImageFormat.Png);
                buffer.Position=0;
                buffer.CopyTo(Console.OpenStandardOutput());
            }
        }
    }
}
'@
[CaptureDesktop]::Write()
