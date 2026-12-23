using System.Buffers.Binary;
using System.Numerics;
using System.Text;

namespace UnboundTools;

/// <summary>The file ID of a class in a prebuilt assembly: the start of the MD4 of its full name.</summary>
internal static class ScriptId
{
    public static int Of(Type type) => FirstWord(Encoding.UTF8.GetBytes("s\0\0\0" + type.Namespace + type.Name));

    private static int FirstWord(byte[] message)
    {
        var padded = new byte[(message.Length + 9 + 63) / 64 * 64];
        message.CopyTo(padded, 0);
        padded[message.Length] = 0x80;
        BinaryPrimitives.WriteInt64LittleEndian(padded.AsSpan(padded.Length - 8), message.Length * 8L);
        Span<uint> state = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476];
        Span<uint> words = stackalloc uint[16];
        for (var at = 0; at < padded.Length; at += 64)
        {
            for (var i = 0; i < 16; i++)
                words[i] = BinaryPrimitives.ReadUInt32LittleEndian(padded.AsSpan(at + i * 4));
            AddBlock(state, words);
        }
        return unchecked((int)state[0]);
    }

    private static void AddBlock(Span<uint> state, ReadOnlySpan<uint> words)
    {
        ReadOnlySpan<int> secondOrder = [0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15];
        ReadOnlySpan<int> thirdOrder = [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15];
        ReadOnlySpan<int> shifts = [3, 7, 11, 19, 3, 5, 9, 13, 3, 9, 11, 15];
        var (a, b, c, d) = (state[0], state[1], state[2], state[3]);
        for (var i = 0; i < 48; i++)
        {
            var (mixed, word) = (i / 16) switch
            {
                0 => ((b & c) | (~b & d), words[i]),
                1 => (unchecked(((b & c) | (b & d) | (c & d)) + 0x5a827999), words[secondOrder[i - 16]]),
                _ => (unchecked((b ^ c ^ d) + 0x6ed9eba1), words[thirdOrder[i - 32]]),
            };
            var turned = BitOperations.RotateLeft(unchecked(a + mixed + word), shifts[i / 16 * 4 + i % 4]);
            (a, b, c, d) = (d, turned, b, c);
        }
        unchecked
        {
            state[0] += a;
            state[1] += b;
            state[2] += c;
            state[3] += d;
        }
    }
}
