using System.Collections;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace Unity.Collections
{
    public enum Allocator { Invalid, None, Temp, TempJob, Persistent, AudioKernel }
    public enum NativeArrayOptions { UninitializedMemory, ClearMemory }
    public enum NativeLeakDetectionMode { Disabled = 1, Enabled, EnabledWithStackTrace }

    public static class NativeLeakDetection
    {
        public static NativeLeakDetectionMode Mode { get; set; } = NativeLeakDetectionMode.Disabled;
    }

    public sealed class ReadOnlyAttribute : Attribute { }
    public sealed class WriteOnlyAttribute : Attribute { }
    public sealed class DeallocateOnJobCompletionAttribute : Attribute { }
    public sealed class NativeDisableParallelForRestrictionAttribute : Attribute { }

    public struct NativeQueue<T>(Allocator allocator) : IDisposable where T : unmanaged
    {
        private System.Collections.Concurrent.ConcurrentQueue<T>? items = allocator == Allocator.Invalid ? null : new();

        public readonly bool IsCreated => items is not null;
        public readonly int Count => items!.Count;
        public readonly void Enqueue(T item) => items!.Enqueue(item);
        public readonly bool TryDequeue(out T item) => items!.TryDequeue(out item);
        public readonly void Clear() => items!.Clear();
        public void Dispose() => items = null;
        public readonly ParallelWriter AsParallelWriter() => new(this);

        public readonly struct ParallelWriter(NativeQueue<T> queue)
        {
            public void Enqueue(T item) => queue.Enqueue(item);
        }
    }

    /// <summary>Memory the garbage collector owns but does not move, so pointers to it stay good for
    /// as long as an array is in use. Disposing only lets go of it.</summary>
    public unsafe struct NativeArray<T> : IDisposable, IEnumerable<T>, IEquatable<NativeArray<T>> where T : struct
    {
        /// <summary>Keeps the memory alive; always pinned.</summary>
        private Array? owner;
        private readonly byte* start;

        private NativeArray(Array? owner, byte* start, int length)
        {
            (this.owner, Length) = (owner, length);
            this.start = start;
        }

        public NativeArray(int length, Allocator allocator, NativeArrayOptions options = NativeArrayOptions.ClearMemory)
        {
            var items = GC.AllocateArray<T>(length, pinned: true);
            // SAFETY: pinned memory doesn't move, and owner keeps it.
            start = (byte*)Unsafe.AsPointer(ref MemoryMarshal.GetArrayDataReference(items));
            (owner, Length) = (items, length);
        }
        public NativeArray(T[] source, Allocator allocator) : this(source.Length, allocator) => CopyFrom(source);
        public NativeArray(NativeArray<T> source, Allocator allocator) : this(source.Length, allocator) => CopyFrom(source);

        /// <summary>Shows pinned bytes as items: writing to one changes the other.</summary>
        internal static NativeArray<T> Over(byte[] pinned, int from, int bytes)
        {
            ArgumentOutOfRangeException.ThrowIfGreaterThan(from + bytes, pinned.Length);
            // SAFETY: inside of the array, whose memory the caller had pinned.
            var start = (byte*)Unsafe.AsPointer(ref MemoryMarshal.GetArrayDataReference(pinned)) + from;
            return new(pinned, start, bytes / Unsafe.SizeOf<T>());
        }

        public int Length { get; private set; }
        public readonly bool IsCreated => owner is not null;

        public readonly T this[int index]
        {
            get => AsReadOnlySpan()[index];
            set => AsSpan()[index] = value;
        }

        // SAFETY: start leads to Length items for as long as owner is kept.
        public readonly Span<T> AsSpan() => new(start, Length);
        public readonly ReadOnlySpan<T> AsReadOnlySpan() => AsSpan();
        public readonly ReadOnly AsReadOnly() => new(this);

        public readonly NativeArray<T> GetSubArray(int start, int length)
        {
            ArgumentOutOfRangeException.ThrowIfGreaterThan(start + length, Length);
            return new(owner, this.start + (long)start * Unsafe.SizeOf<T>(), length);
        }

        /// <summary>The same memory as items of another size.</summary>
        public readonly NativeArray<U> Reinterpret<U>(int expectedSize) where U : struct
        {
            if (expectedSize != Unsafe.SizeOf<T>())
                throw new InvalidOperationException($"items have {Unsafe.SizeOf<T>()} bytes, not {expectedSize}");
            return new(owner, start, checked((int)((long)Length * expectedSize / Unsafe.SizeOf<U>())));
        }
        public readonly NativeArray<U> Reinterpret<U>() where U : struct => Reinterpret<U>(Unsafe.SizeOf<U>());

        public readonly U ReinterpretLoad<U>(int index) where U : struct =>
            MemoryMarshal.Read<U>(MemoryMarshal.AsBytes(AsReadOnlySpan()[index..]));

        public readonly NativeSlice<T> Slice() => new(this);
        public readonly NativeSlice<T> Slice(int start) => new(this, start);
        public readonly NativeSlice<T> Slice(int start, int length) => new(this, start, length);

        public readonly T[] ToArray() => AsSpan().ToArray();
        public readonly void CopyFrom(T[] source) => source.CopyTo(AsSpan());
        public readonly void CopyFrom(NativeArray<T> source) => source.AsSpan().CopyTo(AsSpan());
        public readonly void CopyTo(T[] target) => AsSpan().CopyTo(target);
        public readonly void CopyTo(NativeArray<T> target) => AsSpan().CopyTo(target.AsSpan());
        public static void Copy(NativeArray<T> source, NativeArray<T> target) => target.CopyFrom(source);
        public static void Copy(T[] source, NativeArray<T> target) => target.CopyFrom(source);
        public static void Copy(NativeArray<T> source, T[] target) => source.CopyTo(target);
        public static void Copy(NativeArray<T> source, int from, NativeArray<T> target, int to, int length) =>
            source.AsSpan().Slice(from, length).CopyTo(target.AsSpan()[to..]);

        public void Dispose() => (owner, Length) = (null, 0);
        public Jobs.JobHandle Dispose(Jobs.JobHandle after)
        {
            Dispose();
            return after;
        }

        public readonly IEnumerator<T> GetEnumerator()
        {
            for (var i = 0; i < Length; i++)
                yield return this[i];
        }
        readonly IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();
        public readonly bool Equals(NativeArray<T> other) =>
            start == other.start && Length == other.Length;
        public override readonly bool Equals(object? other) => other is NativeArray<T> a && Equals(a);
        public override readonly int GetHashCode() => HashCode.Combine((nint)start, Length);
        public static bool operator ==(NativeArray<T> a, NativeArray<T> b) => a.Equals(b);
        public static bool operator !=(NativeArray<T> a, NativeArray<T> b) => !a.Equals(b);
        public static implicit operator ReadOnlySpan<T>(NativeArray<T> source) => source.AsReadOnlySpan();
        public static implicit operator Span<T>(NativeArray<T> source) => source.AsSpan();

        public readonly struct ReadOnly(NativeArray<T> source) : IEnumerable<T>
        {
            public int Length => source.Length;
            public T this[int index] => source[index];
            public T[] ToArray() => source.ToArray();
            public ReadOnlySpan<T> AsReadOnlySpan() => source.AsReadOnlySpan();
            public IEnumerator<T> GetEnumerator() => source.GetEnumerator();
            IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();
        }
    }

    public readonly struct NativeSlice<T> : IEnumerable<T> where T : struct
    {
        internal NativeArray<T> Part { get; }

        public NativeSlice(NativeArray<T> source) => Part = source;
        public NativeSlice(NativeArray<T> source, int start) : this(source, start, source.Length - start) { }
        public NativeSlice(NativeArray<T> source, int start, int length) => Part = source.GetSubArray(start, length);

        public static implicit operator NativeSlice<T>(NativeArray<T> source) => new(source);
        public int Length => Part.Length;
        public int Stride => Unsafe.SizeOf<T>();
        public T this[int index]
        {
            get => Part[index];
            set => Part.AsSpan()[index] = value;
        }
        public T[] ToArray() => Part.ToArray();
        public void CopyFrom(NativeSlice<T> source) => Part.CopyFrom(source.Part);
        public void CopyFrom(T[] source) => Part.CopyFrom(source);
        public void CopyTo(NativeArray<T> target) => Part.CopyTo(target);
        public void CopyTo(T[] target) => Part.CopyTo(target);
        public IEnumerator<T> GetEnumerator() => Part.GetEnumerator();
        IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();
    }
}

namespace Unity.Collections.LowLevel.Unsafe
{
    using Reference = System.Runtime.CompilerServices.Unsafe;

    public sealed class NativeDisableContainerSafetyRestrictionAttribute : Attribute { }
    public sealed class NativeDisableUnsafePtrRestrictionAttribute : Attribute { }
    public sealed class NativeContainerAttribute : Attribute { }
    public sealed class NativeContainerIsAtomicWriteOnlyAttribute : Attribute { }
    public sealed class NativeContainerSupportsDeallocateOnJobCompletionAttribute : Attribute { }
    public sealed class WriteAccessRequiredAttribute : Attribute { }

    public static unsafe class NativeArrayUnsafeUtility
    {
        // SAFETY: NativeArray's memory is pinned, and callers keep the array while they use the pointer.
        public static void* GetUnsafePtr<T>(this NativeArray<T> array) where T : struct =>
            Reference.AsPointer(ref MemoryMarshal.GetReference(array.AsSpan()));
        public static void* GetUnsafeReadOnlyPtr<T>(this NativeArray<T> array) where T : struct => array.GetUnsafePtr();
    }

    public static unsafe class NativeSliceUnsafeUtility
    {
        public static void* GetUnsafePtr<T>(this NativeSlice<T> slice) where T : struct => slice.Part.GetUnsafePtr();
        public static void* GetUnsafeReadOnlyPtr<T>(this NativeSlice<T> slice) where T : struct => slice.Part.GetUnsafePtr();
    }

    // SAFETY: as in Unity, callers answer for the pointers and sizes they pass.
    public static unsafe class UnsafeUtility
    {
        public static int SizeOf<T>() where T : struct => Reference.SizeOf<T>();
        public static int AlignOf<T>() where T : struct => Math.Min(SizeOf<T>(), 16);
        public static void* Malloc(long size, int alignment, Allocator allocator) =>
            NativeMemory.AlignedAlloc((nuint)size, (nuint)System.Numerics.BitOperations.RoundUpToPowerOf2((uint)alignment));
        public static void Free(void* memory, Allocator allocator) => NativeMemory.AlignedFree(memory);
        public static void MemCpy(void* target, void* source, long size) => Buffer.MemoryCopy(source, target, size, size);
        public static void MemClear(void* target, long size) => NativeMemory.Clear(target, (nuint)size);
        public static int MemCmp(void* a, void* b, long size) =>
            new ReadOnlySpan<byte>(a, checked((int)size)).SequenceCompareTo(new(b, checked((int)size)));
        public static ref T AsRef<T>(void* pointer) where T : struct => ref Reference.AsRef<T>(pointer);
        public static bool IsBlittable<T>() where T : struct => !RuntimeHelpers.IsReferenceOrContainsReferences<T>();
    }
}
