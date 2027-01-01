using System;
using System.IO;
using System.Text;

namespace Liascape.Helpers;

// What a picture's own bytes say: a server's Content-Type and a tool's exit say less
public static class ImageFile
{
    // the first bytes of a picture the window shows: GIF, PNG, JPEG, WebP, AVIF, BMP, ICO
    public static bool IsPicture(ReadOnlySpan<byte> b)
    {
        if (b.Length < 12) return false;
        if (b.StartsWith("GIF8"u8) || b.StartsWith((ReadOnlySpan<byte>)[0x89, 0x50, 0x4E, 0x47]) || b.StartsWith((ReadOnlySpan<byte>)[0xFF, 0xD8, 0xFF])) return true;
        if (b.StartsWith("RIFF"u8) && b[8..12].SequenceEqual("WEBP"u8)) return true;
        if (b[4..8].SequenceEqual("ftyp"u8)) return Encoding.ASCII.GetString(b[8..12]) is "avif" or "avis" or "mif1" or "msf1";
        return b.StartsWith("BM"u8) || b.StartsWith((ReadOnlySpan<byte>)[0, 0, 1, 0]);
    }

    // a JPEG or GIF ffmpeg wrote, from its first bytes to its end mark: one a full disk cut off has no end
    public static bool Whole(string file)
    {
        try
        {
            using var f = File.OpenRead(file);
            if (f.Length < 12) return false;
            Span<byte> head = stackalloc byte[3], tail = stackalloc byte[2];
            f.ReadExactly(head);
            f.Seek(-2, SeekOrigin.End);
            f.ReadExactly(tail);
            return head.SequenceEqual("GIF"u8) ? tail[1] == 0x3B : head.SequenceEqual((ReadOnlySpan<byte>)[0xFF, 0xD8, 0xFF]) && tail.SequenceEqual((ReadOnlySpan<byte>)[0xFF, 0xD9]);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { return false; }
    }
}
