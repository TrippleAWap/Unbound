using System.Globalization;

namespace UnityEngine;

internal static class Text
{
    public static string Tuple(string format, params ReadOnlySpan<float> values)
    {
        var parts = new string[values.Length];
        for (var i = 0; i < parts.Length; i++)
            parts[i] = values[i].ToString(format, CultureInfo.InvariantCulture);
        return $"({string.Join(", ", parts)})";
    }
}

public struct Vector2(float x, float y) : IEquatable<Vector2>
{
    public float x = x, y = y;

    public static Vector2 zero => default;
    public static Vector2 one => new(1, 1);
    public static Vector2 up => new(0, 1);
    public static Vector2 down => new(0, -1);
    public static Vector2 left => new(-1, 0);
    public static Vector2 right => new(1, 0);

    public float this[int index]
    {
        readonly get => index switch { 0 => x, 1 => y, _ => throw new IndexOutOfRangeException() };
        set
        {
            switch (index)
            {
                case 0: x = value; break;
                case 1: y = value; break;
                default: throw new IndexOutOfRangeException();
            }
        }
    }

    public readonly float sqrMagnitude => Dot(this, this);
    public readonly float magnitude => MathF.Sqrt(sqrMagnitude);
    public readonly Vector2 normalized => magnitude > 1e-5f ? this / magnitude : zero;
    public void Set(float newX, float newY) => (x, y) = (newX, newY);
    public void Normalize() => this = normalized;

    public static float Dot(Vector2 a, Vector2 b) => a.x * b.x + a.y * b.y;
    public static float Distance(Vector2 a, Vector2 b) => (a - b).magnitude;
    public static Vector2 Lerp(Vector2 a, Vector2 b, float t) => a + (b - a) * Mathf.Clamp01(t);
    public static Vector2 Scale(Vector2 a, Vector2 b) => a * b;
    public static Vector2 Min(Vector2 a, Vector2 b) => new(MathF.Min(a.x, b.x), MathF.Min(a.y, b.y));
    public static Vector2 Max(Vector2 a, Vector2 b) => new(MathF.Max(a.x, b.x), MathF.Max(a.y, b.y));

    public static Vector2 operator +(Vector2 a, Vector2 b) => new(a.x + b.x, a.y + b.y);
    public static Vector2 operator -(Vector2 a, Vector2 b) => new(a.x - b.x, a.y - b.y);
    public static Vector2 operator *(Vector2 a, Vector2 b) => new(a.x * b.x, a.y * b.y);
    public static Vector2 operator /(Vector2 a, Vector2 b) => new(a.x / b.x, a.y / b.y);
    public static Vector2 operator -(Vector2 a) => new(-a.x, -a.y);
    public static Vector2 operator *(Vector2 a, float d) => new(a.x * d, a.y * d);
    public static Vector2 operator *(float d, Vector2 a) => a * d;
    public static Vector2 operator /(Vector2 a, float d) => new(a.x / d, a.y / d);
    public static bool operator ==(Vector2 a, Vector2 b) => (a - b).sqrMagnitude < 9.99999944e-11f;
    public static bool operator !=(Vector2 a, Vector2 b) => !(a == b);
    public static implicit operator Vector2(Vector3 v) => new(v.x, v.y);
    public static implicit operator Vector3(Vector2 v) => new(v.x, v.y, 0);

    public readonly bool Equals(Vector2 other) => x.Equals(other.x) && y.Equals(other.y);
    public override readonly bool Equals(object? other) => other is Vector2 v && Equals(v);
    public override readonly int GetHashCode() => HashCode.Combine(x, y);
    public override readonly string ToString() => ToString("F2");
    public readonly string ToString(string format) => Text.Tuple(format, x, y);
}

public struct Vector3(float x, float y, float z) : IEquatable<Vector3>
{
    public float x = x, y = y, z = z;

    public Vector3(float x, float y) : this(x, y, 0) { }

    public static Vector3 zero => default;
    public static Vector3 one => new(1, 1, 1);
    public static Vector3 up => new(0, 1, 0);
    public static Vector3 down => new(0, -1, 0);
    public static Vector3 left => new(-1, 0, 0);
    public static Vector3 right => new(1, 0, 0);
    public static Vector3 forward => new(0, 0, 1);
    public static Vector3 back => new(0, 0, -1);
    public static Vector3 positiveInfinity => one * float.PositiveInfinity;
    public static Vector3 negativeInfinity => one * float.NegativeInfinity;

    public float this[int index]
    {
        readonly get => index switch { 0 => x, 1 => y, 2 => z, _ => throw new IndexOutOfRangeException() };
        set
        {
            switch (index)
            {
                case 0: x = value; break;
                case 1: y = value; break;
                case 2: z = value; break;
                default: throw new IndexOutOfRangeException();
            }
        }
    }

    public readonly float sqrMagnitude => Dot(this, this);
    public readonly float magnitude => MathF.Sqrt(sqrMagnitude);
    public readonly Vector3 normalized => magnitude > 1e-5f ? this / magnitude : zero;
    public void Set(float newX, float newY, float newZ) => (x, y, z) = (newX, newY, newZ);
    public void Normalize() => this = normalized;
    public void Scale(Vector3 scale) => this = Scale(this, scale);

    public static float Dot(Vector3 a, Vector3 b) => a.x * b.x + a.y * b.y + a.z * b.z;
    public static Vector3 Cross(Vector3 a, Vector3 b) =>
        new(a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x);
    public static float Distance(Vector3 a, Vector3 b) => (a - b).magnitude;
    public static float Magnitude(Vector3 a) => a.magnitude;
    public static float SqrMagnitude(Vector3 a) => a.sqrMagnitude;
    public static Vector3 Normalize(Vector3 a) => a.normalized;
    public static Vector3 Lerp(Vector3 a, Vector3 b, float t) => LerpUnclamped(a, b, Mathf.Clamp01(t));
    public static Vector3 LerpUnclamped(Vector3 a, Vector3 b, float t) => a + (b - a) * t;
    public static Vector3 Scale(Vector3 a, Vector3 b) => new(a.x * b.x, a.y * b.y, a.z * b.z);
    public static Vector3 Min(Vector3 a, Vector3 b) =>
        new(MathF.Min(a.x, b.x), MathF.Min(a.y, b.y), MathF.Min(a.z, b.z));
    public static Vector3 Max(Vector3 a, Vector3 b) =>
        new(MathF.Max(a.x, b.x), MathF.Max(a.y, b.y), MathF.Max(a.z, b.z));

    public static Vector3 Project(Vector3 v, Vector3 onto)
    {
        var length = onto.sqrMagnitude;
        return length < float.Epsilon ? zero : onto * (Dot(v, onto) / length);
    }

    public static Vector3 ProjectOnPlane(Vector3 v, Vector3 normal) => v - Project(v, normal);

    public static float Angle(Vector3 from, Vector3 to)
    {
        var lengths = MathF.Sqrt(from.sqrMagnitude * to.sqrMagnitude);
        return lengths < 1e-15f ? 0 : MathF.Acos(Math.Clamp(Dot(from, to) / lengths, -1, 1)) * Mathf.Rad2Deg;
    }

    public static Vector3 operator +(Vector3 a, Vector3 b) => new(a.x + b.x, a.y + b.y, a.z + b.z);
    public static Vector3 operator -(Vector3 a, Vector3 b) => new(a.x - b.x, a.y - b.y, a.z - b.z);
    public static Vector3 operator -(Vector3 a) => new(-a.x, -a.y, -a.z);
    public static Vector3 operator *(Vector3 a, float d) => new(a.x * d, a.y * d, a.z * d);
    public static Vector3 operator *(float d, Vector3 a) => a * d;
    public static Vector3 operator /(Vector3 a, float d) => new(a.x / d, a.y / d, a.z / d);
    public static bool operator ==(Vector3 a, Vector3 b) => (a - b).sqrMagnitude < 9.99999944e-11f;
    public static bool operator !=(Vector3 a, Vector3 b) => !(a == b);

    public readonly bool Equals(Vector3 other) => x.Equals(other.x) && y.Equals(other.y) && z.Equals(other.z);
    public override readonly bool Equals(object? other) => other is Vector3 v && Equals(v);
    public override readonly int GetHashCode() => HashCode.Combine(x, y, z);
    public override readonly string ToString() => ToString("F2");
    public readonly string ToString(string format) => Text.Tuple(format, x, y, z);
}

public struct Vector4(float x, float y, float z, float w) : IEquatable<Vector4>
{
    public float x = x, y = y, z = z, w = w;

    public Vector4(float x, float y, float z) : this(x, y, z, 0) { }
    public Vector4(float x, float y) : this(x, y, 0, 0) { }

    public static Vector4 zero => default;
    public static Vector4 one => new(1, 1, 1, 1);

    public float this[int index]
    {
        readonly get => index switch { 0 => x, 1 => y, 2 => z, 3 => w, _ => throw new IndexOutOfRangeException() };
        set
        {
            switch (index)
            {
                case 0: x = value; break;
                case 1: y = value; break;
                case 2: z = value; break;
                case 3: w = value; break;
                default: throw new IndexOutOfRangeException();
            }
        }
    }

    public readonly float sqrMagnitude => Dot(this, this);
    public readonly float magnitude => MathF.Sqrt(sqrMagnitude);
    public static float Dot(Vector4 a, Vector4 b) => a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
    public static Vector4 Min(Vector4 a, Vector4 b) =>
        new(MathF.Min(a.x, b.x), MathF.Min(a.y, b.y), MathF.Min(a.z, b.z), MathF.Min(a.w, b.w));
    public static Vector4 Max(Vector4 a, Vector4 b) =>
        new(MathF.Max(a.x, b.x), MathF.Max(a.y, b.y), MathF.Max(a.z, b.z), MathF.Max(a.w, b.w));
    public static Vector4 Lerp(Vector4 a, Vector4 b, float t) => a + (b - a) * Mathf.Clamp01(t);

    public static Vector4 operator +(Vector4 a, Vector4 b) => new(a.x + b.x, a.y + b.y, a.z + b.z, a.w + b.w);
    public static Vector4 operator -(Vector4 a, Vector4 b) => new(a.x - b.x, a.y - b.y, a.z - b.z, a.w - b.w);
    public static Vector4 operator *(Vector4 a, float d) => new(a.x * d, a.y * d, a.z * d, a.w * d);
    public static Vector4 operator *(float d, Vector4 a) => a * d;
    public static Vector4 operator /(Vector4 a, float d) => a * (1 / d);
    public static bool operator ==(Vector4 a, Vector4 b) => (a - b).sqrMagnitude < 9.99999944e-11f;
    public static bool operator !=(Vector4 a, Vector4 b) => !(a == b);
    public static implicit operator Vector4(Vector3 v) => new(v.x, v.y, v.z, 0);
    public static implicit operator Vector3(Vector4 v) => new(v.x, v.y, v.z);
    public static implicit operator Vector4(Vector2 v) => new(v.x, v.y, 0, 0);
    public static implicit operator Vector2(Vector4 v) => new(v.x, v.y);

    public readonly bool Equals(Vector4 other) =>
        x.Equals(other.x) && y.Equals(other.y) && z.Equals(other.z) && w.Equals(other.w);
    public override readonly bool Equals(object? other) => other is Vector4 v && Equals(v);
    public override readonly int GetHashCode() => HashCode.Combine(x, y, z, w);
    public override readonly string ToString() => ToString("F2");
    public readonly string ToString(string format) => Text.Tuple(format, x, y, z, w);
}

public record struct Vector2Int(int x, int y)
{
    public static Vector2Int zero => default;
    public static Vector2Int one => new(1, 1);
    public static Vector2Int operator +(Vector2Int a, Vector2Int b) => new(a.x + b.x, a.y + b.y);
    public static Vector2Int operator -(Vector2Int a, Vector2Int b) => new(a.x - b.x, a.y - b.y);
    public static implicit operator Vector2(Vector2Int v) => new(v.x, v.y);
    public override readonly string ToString() => $"({x}, {y})";
}

public record struct Vector3Int(int x, int y, int z)
{
    public static Vector3Int zero => default;
    public static Vector3Int one => new(1, 1, 1);
    public static implicit operator Vector3(Vector3Int v) => new(v.x, v.y, v.z);
    public override readonly string ToString() => $"({x}, {y}, {z})";
}
