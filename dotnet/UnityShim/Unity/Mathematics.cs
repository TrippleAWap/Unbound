#pragma warning disable CS8981 // The real names are lower case.
using UnityEngine;

namespace Unity.Mathematics;

public struct float3(float x, float y, float z)
{
    public float x = x, y = y, z = z;
    public static implicit operator Vector3(float3 v) => new(v.x, v.y, v.z);
    public static implicit operator float3(Vector3 v) => new(v.x, v.y, v.z);
}

public struct float4(float x, float y, float z, float w)
{
    public float x = x, y = y, z = z, w = w;
    public static implicit operator Vector4(float4 v) => new(v.x, v.y, v.z, v.w);
    public static implicit operator float4(Vector4 v) => new(v.x, v.y, v.z, v.w);
    public static bool4 operator !=(float4 a, float4 b) => new(a.x != b.x, a.y != b.y, a.z != b.z, a.w != b.w);
    public static bool4 operator ==(float4 a, float4 b) => new(a.x == b.x, a.y == b.y, a.z == b.z, a.w == b.w);
    public override readonly bool Equals(object? other) => other is float4 v && math.all(this == v);
    public override readonly int GetHashCode() => HashCode.Combine(x, y, z, w);
}

public struct bool4(bool x, bool y, bool z, bool w)
{
    public bool x = x, y = y, z = z, w = w;
}

public struct quaternion(float x, float y, float z, float w)
{
    public float4 value = new(x, y, z, w);

    public static implicit operator Quaternion(quaternion q) => new(q.value.x, q.value.y, q.value.z, q.value.w);
    public static implicit operator quaternion(Quaternion q) => new(q.x, q.y, q.z, q.w);

    /// <summary>Turns around x first, then y, then z. Angles are in radians.</summary>
    public static quaternion EulerXYZ(float3 radians)
    {
        var degrees = (Vector3)radians * Mathf.Rad2Deg;
        return Quaternion.AngleAxis(degrees.z, Vector3.forward) * Quaternion.AngleAxis(degrees.y, Vector3.up)
            * Quaternion.AngleAxis(degrees.x, Vector3.right);
    }
}

public static class math
{
    public static bool all(bool4 b) => b.x && b.y && b.z && b.w;
    public static bool any(bool4 b) => b.x || b.y || b.z || b.w;
    public static float dot(float3 a, float3 b) => Vector3.Dot(a, b);
    public static float lengthsq(float3 v) => dot(v, v);
    public static float lengthsq(float4 v) => v.x * v.x + v.y * v.y + v.z * v.z + v.w * v.w;

    /// <summary>Unlike <see cref="Vector3.normalized"/>, only gives up on vectors too short to divide by.</summary>
    public static float3 normalizesafe(float3 v, float3 otherwise = default)
    {
        const float SmallestNormal = 1.175494351e-38f;
        var squared = lengthsq(v);
        return squared > SmallestNormal ? (Vector3)v * (1 / MathF.Sqrt(squared)) : otherwise;
    }
}
