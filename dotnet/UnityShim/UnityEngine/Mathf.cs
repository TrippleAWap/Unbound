namespace UnityEngine;

public struct Mathf
{
    public const float PI = MathF.PI;
    public const float Infinity = float.PositiveInfinity;
    public const float NegativeInfinity = float.NegativeInfinity;
    public const float Deg2Rad = PI / 180;
    public const float Rad2Deg = 180 / PI;
    public static readonly float Epsilon = float.Epsilon;

    public static float HalfToFloat(ushort half) => (float)BitConverter.UInt16BitsToHalf(half);
    public static ushort FloatToHalf(float f) => BitConverter.HalfToUInt16Bits((Half)f);
    public static float Abs(float f) => MathF.Abs(f);
    public static int Abs(int i) => Math.Abs(i);
    public static float Sqrt(float f) => MathF.Sqrt(f);
    public static float Pow(float f, float p) => MathF.Pow(f, p);
    public static float Exp(float f) => MathF.Exp(f);
    public static float Log(float f) => MathF.Log(f);
    public static float Log(float f, float p) => MathF.Log(f, p);
    public static float Log10(float f) => MathF.Log10(f);
    public static float Sin(float f) => MathF.Sin(f);
    public static float Cos(float f) => MathF.Cos(f);
    public static float Tan(float f) => MathF.Tan(f);
    public static float Asin(float f) => MathF.Asin(f);
    public static float Acos(float f) => MathF.Acos(f);
    public static float Atan(float f) => MathF.Atan(f);
    public static float Atan2(float y, float x) => MathF.Atan2(y, x);
    public static float Floor(float f) => MathF.Floor(f);
    public static float Ceil(float f) => MathF.Ceiling(f);
    public static float Round(float f) => MathF.Round(f);
    public static int FloorToInt(float f) => (int)MathF.Floor(f);
    public static int CeilToInt(float f) => (int)MathF.Ceiling(f);
    public static int RoundToInt(float f) => (int)MathF.Round(f);
    public static float Sign(float f) => f >= 0 ? 1 : -1;
    public static float Min(float a, float b) => a < b ? a : b;
    public static float Max(float a, float b) => a > b ? a : b;
    public static int Min(int a, int b) => Math.Min(a, b);
    public static int Max(int a, int b) => Math.Max(a, b);
    public static float Min(params float[] values) => values.Length == 0 ? 0 : values.Min();
    public static float Max(params float[] values) => values.Length == 0 ? 0 : values.Max();
    public static int Min(params int[] values) => values.Length == 0 ? 0 : values.Min();
    public static int Max(params int[] values) => values.Length == 0 ? 0 : values.Max();
    public static float Clamp(float value, float min, float max) => value < min ? min : value > max ? max : value;
    public static int Clamp(int value, int min, int max) => value < min ? min : value > max ? max : value;
    public static float Clamp01(float value) => Clamp(value, 0, 1);
    public static float Lerp(float a, float b, float t) => a + (b - a) * Clamp01(t);
    public static float LerpUnclamped(float a, float b, float t) => a + (b - a) * t;
    public static float InverseLerp(float a, float b, float value) => a == b ? 0 : Clamp01((value - a) / (b - a));
    public static float Repeat(float t, float length) => Clamp(t - Floor(t / length) * length, 0, length);
    public static bool Approximately(float a, float b) =>
        Abs(b - a) < Max(1e-6f * Max(Abs(a), Abs(b)), Epsilon * 8);
    public static bool IsPowerOfTwo(int value) => System.Numerics.BitOperations.IsPow2(value);
    public static int NextPowerOfTwo(int value) => (int)System.Numerics.BitOperations.RoundUpToPowerOf2((uint)value);

    public static int ClosestPowerOfTwo(int value)
    {
        var above = NextPowerOfTwo(value);
        var below = above >> 1;
        return value - below < above - value ? below : above;
    }

    public static float GammaToLinearSpace(float value) => value switch
    {
        <= 0.04045f => value / 12.92f,
        < 1 => Pow((value + 0.055f) / 1.055f, 2.4f),
        _ => Pow(value, 2.2f),
    };

    public static float LinearToGammaSpace(float value) => value switch
    {
        <= 0 => 0,
        <= 0.0031308f => value * 12.92f,
        < 1 => 1.055f * Pow(value, 1 / 2.4f) - 0.055f,
        _ => Pow(value, 1 / 2.2f),
    };
}
