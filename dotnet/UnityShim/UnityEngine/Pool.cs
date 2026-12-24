namespace UnityEngine.Pool;

/// <summary>Gives a list back when its scope ends.</summary>
public readonly struct PooledObject<T>(T value, Action<T> release) : IDisposable where T : class
{
    public void Dispose() => release(value);
}

public static class ListPool<T>
{
    private static readonly Stack<List<T>> Free = new();

    public static List<T> Get() => Free.TryPop(out var list) ? list : [];
    public static PooledObject<List<T>> Get(out List<T> value) => new(value = Get(), Release);

    public static void Release(List<T> toRelease)
    {
        toRelease.Clear();
        Free.Push(toRelease);
    }
}
