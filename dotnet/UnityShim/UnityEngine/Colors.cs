using System.Globalization;

namespace UnityEngine;

public struct Color(float r, float g, float b, float a) : IEquatable<Color>
{
    public float r = r, g = g, b = b, a = a;

    public Color(float r, float g, float b) : this(r, g, b, 1) { }

    public static Color red => new(1, 0, 0);
    public static Color green => new(0, 1, 0);
    public static Color blue => new(0, 0, 1);
    public static Color white => new(1, 1, 1);
    public static Color black => new(0, 0, 0);
    public static Color yellow => new(1, 0.92156863f, 0.015686275f);
    public static Color cyan => new(0, 1, 1);
    public static Color magenta => new(1, 0, 1);
    public static Color gray => new(0.5f, 0.5f, 0.5f);
    public static Color grey => gray;
    public static Color clear => default;

    public readonly Color linear =>
        new(Mathf.GammaToLinearSpace(r), Mathf.GammaToLinearSpace(g), Mathf.GammaToLinearSpace(b), a);
    public readonly Color gamma =>
        new(Mathf.LinearToGammaSpace(r), Mathf.LinearToGammaSpace(g), Mathf.LinearToGammaSpace(b), a);
    public readonly float grayscale => 0.299f * r + 0.587f * g + 0.114f * b;
    public readonly float maxColorComponent => MathF.Max(MathF.Max(r, g), b);

    public float this[int index]
    {
        readonly get => ((Vector4)this)[index];
        set
        {
            Vector4 parts = this;
            parts[index] = value;
            this = parts;
        }
    }

    public static Color Lerp(Color a, Color b, float t) => a + (b - a) * Mathf.Clamp01(t);

    public static void RGBToHSV(Color color, out float h, out float s, out float v)
    {
        v = color.maxColorComponent;
        var range = v - MathF.Min(MathF.Min(color.r, color.g), color.b);
        s = v == 0 ? 0 : range / v;
        h = 0;
        if (range == 0)
            return;
        if (v == color.r)
            h = (color.g - color.b) / range;
        else if (v == color.g)
            h = 2 + (color.b - color.r) / range;
        else
            h = 4 + (color.r - color.g) / range;
        h = Mathf.Repeat(h / 6, 1);
    }

    public static Color HSVToRGB(float h, float s, float v)
    {
        float Channel(float offset)
        {
            var k = (offset + h * 6) % 6;
            return v - v * s * Math.Clamp(Math.Min(k, 4 - k), 0, 1);
        }
        return new(Channel(5), Channel(3), Channel(1));
    }

    public static Color operator +(Color a, Color b) => new(a.r + b.r, a.g + b.g, a.b + b.b, a.a + b.a);
    public static Color operator -(Color a, Color b) => new(a.r - b.r, a.g - b.g, a.b - b.b, a.a - b.a);
    public static Color operator *(Color a, Color b) => new(a.r * b.r, a.g * b.g, a.b * b.b, a.a * b.a);
    public static Color operator *(Color a, float d) => new(a.r * d, a.g * d, a.b * d, a.a * d);
    public static Color operator *(float d, Color a) => a * d;
    public static Color operator /(Color a, float d) => a * (1 / d);
    public static bool operator ==(Color a, Color b) => (Vector4)a == (Vector4)b;
    public static bool operator !=(Color a, Color b) => !(a == b);
    public static implicit operator Vector4(Color c) => new(c.r, c.g, c.b, c.a);
    public static implicit operator Color(Vector4 v) => new(v.x, v.y, v.z, v.w);

    public readonly bool Equals(Color other) => ((Vector4)this).Equals((Vector4)other);
    public override readonly bool Equals(object? other) => other is Color c && Equals(c);
    public override readonly int GetHashCode() => HashCode.Combine(r, g, b, a);
    public override readonly string ToString() => "RGBA" + Text.Tuple("F3", r, g, b, a);
}

public struct Color32(byte r, byte g, byte b, byte a)
{
    public byte r = r, g = g, b = b, a = a;

    public static implicit operator Color32(Color c) => new(Byte(c.r), Byte(c.g), Byte(c.b), Byte(c.a));
    public static implicit operator Color(Color32 c) => new(c.r / 255f, c.g / 255f, c.b / 255f, c.a / 255f);
    private static byte Byte(float channel) => (byte)MathF.Round(Mathf.Clamp01(channel) * 255);
    public override readonly string ToString() => $"RGBA({r}, {g}, {b}, {a})";
}

public static class ColorUtility
{
    public static string ToHtmlStringRGBA(Color color)
    {
        Color32 c = color;
        return $"{c.r:X2}{c.g:X2}{c.b:X2}{c.a:X2}";
    }

    public static string ToHtmlStringRGB(Color color) => ToHtmlStringRGBA(color)[..6];

    public static bool TryParseHtmlString(string html, out Color color)
    {
        color = Color.white;
        var hex = html.TrimStart('#');
        if (hex.Length is 3 or 4)
            hex = string.Concat(hex.Select(c => new string(c, 2)));
        if (hex.Length == 6)
            hex += "FF";
        if (hex.Length != 8 || !uint.TryParse(hex, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var value))
            return false;
        color = new Color32((byte)(value >> 24), (byte)(value >> 16), (byte)(value >> 8), (byte)value);
        return true;
    }
}

public enum ColorSpace
{
    Uninitialized = -1,
    Gamma,
    Linear,
}

public static class QualitySettings
{
    public static ColorSpace activeColorSpace => ColorSpace.Linear;
}
