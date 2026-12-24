using System.Buffers.Binary;
using System.Security.Cryptography;

namespace UnityEngine;

public readonly struct Hash128(ulong u64_0, ulong u64_1) : IEquatable<Hash128>
{
    private readonly (ulong First, ulong Second) parts = (u64_0, u64_1);

    internal Hash128(ReadOnlySpan<byte> bytes)
        : this(BinaryPrimitives.ReadUInt64LittleEndian(bytes), BinaryPrimitives.ReadUInt64LittleEndian(bytes[sizeof(ulong)..])) { }

    public bool isValid => parts != default;
    public static Hash128 Compute(string text) => new(MD5.HashData(System.Text.Encoding.UTF8.GetBytes(text)));

    public bool Equals(Hash128 other) => parts == other.parts;
    public override bool Equals(object? other) => other is Hash128 h && Equals(h);
    public override int GetHashCode() => parts.GetHashCode();
    public override string ToString() => $"{parts.First:x16}{parts.Second:x16}";
    public static bool operator ==(Hash128 a, Hash128 b) => a.Equals(b);
    public static bool operator !=(Hash128 a, Hash128 b) => !a.Equals(b);
}
