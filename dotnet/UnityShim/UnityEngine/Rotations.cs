namespace UnityEngine;

public struct Quaternion(float x, float y, float z, float w) : IEquatable<Quaternion>
{
    public float x = x, y = y, z = z, w = w;

    public static Quaternion identity => new(0, 0, 0, 1);

    public static Quaternion Euler(Vector3 degrees) => Euler(degrees.x, degrees.y, degrees.z);

    /// <summary>Turns about z, then x, then y.</summary>
    public static Quaternion Euler(float x, float y, float z) =>
        AngleAxis(y, Vector3.up) * AngleAxis(x, Vector3.right) * AngleAxis(z, Vector3.forward);

    public static Quaternion AngleAxis(float degrees, Vector3 axis)
    {
        var (sin, cos) = MathF.SinCos(degrees * Mathf.Deg2Rad / 2);
        var unit = axis.normalized * sin;
        return new(unit.x, unit.y, unit.z, cos);
    }

    public static Quaternion LookRotation(Vector3 forward) => LookRotation(forward, Vector3.up);

    /// <summary>Turns z to <paramref name="forward"/> and y as near to <paramref name="up"/> as that leaves it.</summary>
    public static Quaternion LookRotation(Vector3 forward, Vector3 up)
    {
        var z = forward.normalized;
        if (z == Vector3.zero)
            return identity;
        var x = Vector3.Cross(up, z).normalized;
        return x == Vector3.zero ? FromToRotation(Vector3.forward, z) : FromAxes(x, Vector3.Cross(z, x), z);
    }

    /// <summary>The shortest turn from one direction to another.</summary>
    public static Quaternion FromToRotation(Vector3 from, Vector3 to)
    {
        var (a, b) = (from.normalized, to.normalized);
        var dot = Vector3.Dot(a, b);
        if (dot > -0.999999f)
        {
            var axis = Vector3.Cross(a, b);
            return Normalize(new(axis.x, axis.y, axis.z, 1 + dot));
        }
        var aside = Vector3.Cross(Vector3.right, a);
        return AngleAxis(180, aside.sqrMagnitude > 1e-6f ? aside : Vector3.Cross(Vector3.up, a));
    }

    /// <summary>The rotation that takes the axes to three directions at right angles.</summary>
    internal static Quaternion FromAxes(Vector3 x, Vector3 y, Vector3 z)
    {
        var q = System.Numerics.Quaternion.CreateFromRotationMatrix(new(
            x.x, x.y, x.z, 0, y.x, y.y, y.z, 0, z.x, z.y, z.z, 0, 0, 0, 0, 1));
        return new(q.X, q.Y, q.Z, q.W);
    }

    public static float Dot(Quaternion a, Quaternion b) => a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
    public static Quaternion Inverse(Quaternion q) => new(-q.x, -q.y, -q.z, q.w);

    public static float Angle(Quaternion a, Quaternion b)
    {
        var dot = MathF.Min(MathF.Abs(Dot(a, b)), 1);
        return dot > 0.999999f ? 0 : MathF.Acos(dot) * 2 * Mathf.Rad2Deg;
    }

    public static Quaternion Normalize(Quaternion q)
    {
        var length = MathF.Sqrt(Dot(q, q));
        return length < 1e-15f ? identity : new(q.x / length, q.y / length, q.z / length, q.w / length);
    }

    public readonly Quaternion normalized => Normalize(this);

    public Vector3 eulerAngles
    {
        readonly get
        {
            var sinX = 2 * (w * x - y * z);
            if (MathF.Abs(sinX) > 0.99999f)
            {
                var turn = 2 * MathF.Atan2(y, w) * Mathf.Rad2Deg;
                return new(sinX > 0 ? 90 : 270, Positive(turn), 0);
            }
            return new(
                Positive(MathF.Asin(sinX) * Mathf.Rad2Deg),
                Positive(MathF.Atan2(2 * (w * y + x * z), 1 - 2 * (x * x + y * y)) * Mathf.Rad2Deg),
                Positive(MathF.Atan2(2 * (w * z + x * y), 1 - 2 * (x * x + z * z)) * Mathf.Rad2Deg)
            );
        }
        set => this = Euler(value);
    }

    private static float Positive(float degrees) => degrees < 0 ? degrees + 360 : degrees;

    public static Quaternion operator *(Quaternion a, Quaternion b) => new(
        a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        a.w * b.y + a.y * b.w + a.z * b.x - a.x * b.z,
        a.w * b.z + a.z * b.w + a.x * b.y - a.y * b.x,
        a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z
    );

    public static Vector3 operator *(Quaternion q, Vector3 v)
    {
        var axis = new Vector3(q.x, q.y, q.z);
        var side = Vector3.Cross(axis, v) * 2;
        return v + side * q.w + Vector3.Cross(axis, side);
    }

    public static bool operator ==(Quaternion a, Quaternion b) => Dot(a, b) > 0.999999f;
    public static bool operator !=(Quaternion a, Quaternion b) => !(a == b);
    public readonly bool Equals(Quaternion other) =>
        x.Equals(other.x) && y.Equals(other.y) && z.Equals(other.z) && w.Equals(other.w);
    public override readonly bool Equals(object? other) => other is Quaternion q && Equals(q);
    public override readonly int GetHashCode() => HashCode.Combine(x, y, z, w);
    public override readonly string ToString() => Text.Tuple("F5", x, y, z, w);
}

/// <summary>A column-major matrix: <c>m21</c> is row 2 of column 1.</summary>
public struct Matrix4x4(Vector4 column0, Vector4 column1, Vector4 column2, Vector4 column3) : IEquatable<Matrix4x4>
{
    public float m00 = column0.x, m10 = column0.y, m20 = column0.z, m30 = column0.w;
    public float m01 = column1.x, m11 = column1.y, m21 = column1.z, m31 = column1.w;
    public float m02 = column2.x, m12 = column2.y, m22 = column2.z, m32 = column2.w;
    public float m03 = column3.x, m13 = column3.y, m23 = column3.z, m33 = column3.w;

    public static Matrix4x4 zero => default;
    public static Matrix4x4 identity => new(new(1, 0, 0, 0), new(0, 1, 0, 0), new(0, 0, 1, 0), new(0, 0, 0, 1));

    public static Matrix4x4 TRS(Vector3 position, Quaternion rotation, Vector3 scale) => new(
        rotation * Vector3.right * scale.x,
        rotation * Vector3.up * scale.y,
        rotation * Vector3.forward * scale.z,
        new(position.x, position.y, position.z, 1)
    );

    public static Matrix4x4 Translate(Vector3 v) => TRS(v, Quaternion.identity, Vector3.one);
    public static Matrix4x4 Rotate(Quaternion q) => TRS(Vector3.zero, q, Vector3.one);
    public static Matrix4x4 Scale(Vector3 v) => TRS(Vector3.zero, Quaternion.identity, v);

    public readonly Vector4 GetColumn(int index) => index switch
    {
        0 => new(m00, m10, m20, m30),
        1 => new(m01, m11, m21, m31),
        2 => new(m02, m12, m22, m32),
        3 => new(m03, m13, m23, m33),
        _ => throw new IndexOutOfRangeException(),
    };

    public readonly Vector4 GetRow(int index) => new(this[index, 0], this[index, 1], this[index, 2], this[index, 3]);

    public void SetColumn(int index, Vector4 column)
    {
        for (var row = 0; row < 4; row++)
            this[row, index] = column[row];
    }

    public float this[int row, int column]
    {
        readonly get => GetColumn(column)[row];
        set
        {
            Span<Vector4> columns = [GetColumn(0), GetColumn(1), GetColumn(2), GetColumn(3)];
            columns[column][row] = value;
            this = new(columns[0], columns[1], columns[2], columns[3]);
        }
    }

    public float this[int index]
    {
        readonly get => this[index % 4, index / 4];
        set => this[index % 4, index / 4] = value;
    }

    public readonly Vector3 MultiplyVector(Vector3 v) => GetColumn(0) * v.x + GetColumn(1) * v.y + GetColumn(2) * v.z;
    public readonly Vector3 MultiplyPoint3x4(Vector3 v) => MultiplyVector(v) + (Vector3)GetColumn(3);

    public readonly Vector3 MultiplyPoint(Vector3 v)
    {
        var point = this * new Vector4(v.x, v.y, v.z, 1);
        return (Vector3)point / point.w;
    }

    public readonly Matrix4x4 transpose => new(GetRow(0), GetRow(1), GetRow(2), GetRow(3));
    public readonly Matrix4x4 inverse =>
        System.Numerics.Matrix4x4.Invert(Transposed(), out var inverted) ? FromTransposed(inverted) : zero;
    public readonly float determinant => Transposed().GetDeterminant();

    public readonly Vector3 GetPosition() => GetColumn(3);
    public readonly Quaternion rotation => Quaternion.LookRotation(GetColumn(2), GetColumn(1));

    public readonly Vector3 lossyScale
    {
        get
        {
            var x = ((Vector3)GetColumn(0)).magnitude;
            var isMirrored = determinant < 0;
            return new(isMirrored ? -x : x, ((Vector3)GetColumn(1)).magnitude, ((Vector3)GetColumn(2)).magnitude);
        }
    }

    // System.Numerics has rows where Unity has columns.
    private readonly System.Numerics.Matrix4x4 Transposed() => new(
        m00, m10, m20, m30, m01, m11, m21, m31, m02, m12, m22, m32, m03, m13, m23, m33);

    private static Matrix4x4 FromTransposed(System.Numerics.Matrix4x4 m) => new(
        new(m.M11, m.M12, m.M13, m.M14),
        new(m.M21, m.M22, m.M23, m.M24),
        new(m.M31, m.M32, m.M33, m.M34),
        new(m.M41, m.M42, m.M43, m.M44)
    );

    public static Vector4 operator *(Matrix4x4 m, Vector4 v) =>
        m.GetColumn(0) * v.x + m.GetColumn(1) * v.y + m.GetColumn(2) * v.z + m.GetColumn(3) * v.w;
    public static Matrix4x4 operator *(Matrix4x4 a, Matrix4x4 b) =>
        new(a * b.GetColumn(0), a * b.GetColumn(1), a * b.GetColumn(2), a * b.GetColumn(3));
    public static bool operator ==(Matrix4x4 a, Matrix4x4 b) =>
        a.GetColumn(0) == b.GetColumn(0) && a.GetColumn(1) == b.GetColumn(1)
        && a.GetColumn(2) == b.GetColumn(2) && a.GetColumn(3) == b.GetColumn(3);
    public static bool operator !=(Matrix4x4 a, Matrix4x4 b) => !(a == b);
    public readonly bool Equals(Matrix4x4 other) => Transposed().Equals(other.Transposed());
    public override readonly bool Equals(object? other) => other is Matrix4x4 m && Equals(m);
    public override readonly int GetHashCode() => Transposed().GetHashCode();
}
