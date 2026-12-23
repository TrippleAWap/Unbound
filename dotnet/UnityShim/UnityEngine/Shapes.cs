namespace UnityEngine;

public struct Rect(float x, float y, float width, float height)
{
    public float x { get; set; } = x;
    public float y { get; set; } = y;
    public float width { get; set; } = width;
    public float height { get; set; } = height;

    public Rect(Vector2 position, Vector2 size) : this(position.x, position.y, size.x, size.y) { }

    public static Rect zero => default;

    public Vector2 position
    {
        readonly get => new(x, y);
        set => (x, y) = (value.x, value.y);
    }

    public Vector2 size
    {
        readonly get => new(width, height);
        set => (width, height) = (value.x, value.y);
    }

    public readonly Vector2 center => position + size / 2;
    public readonly Vector2 min => position;
    public readonly Vector2 max => position + size;

    public float xMin
    {
        readonly get => x;
        set => (width, x) = (xMax - value, value);
    }

    public float yMin
    {
        readonly get => y;
        set => (height, y) = (yMax - value, value);
    }

    public float xMax
    {
        readonly get => x + width;
        set => width = value - x;
    }

    public float yMax
    {
        readonly get => y + height;
        set => height = value - y;
    }

    public readonly bool Contains(Vector2 point) =>
        point.x >= xMin && point.x < xMax && point.y >= yMin && point.y < yMax;
}

public record struct RectInt(int x, int y, int width, int height);

public record struct BoundsInt(Vector3Int position, Vector3Int size);

public struct Bounds(Vector3 center, Vector3 size) : IEquatable<Bounds>
{
    public Vector3 center { get; set; } = center;
    public Vector3 extents { get; set; } = size / 2;

    public Vector3 size
    {
        readonly get => extents * 2;
        set => extents = value / 2;
    }

    public Vector3 min
    {
        readonly get => center - extents;
        set => SetMinMax(value, max);
    }

    public Vector3 max
    {
        readonly get => center + extents;
        set => SetMinMax(min, value);
    }

    public void SetMinMax(Vector3 min, Vector3 max)
    {
        extents = (max - min) / 2;
        center = min + extents;
    }

    public void Encapsulate(Vector3 point) => SetMinMax(Vector3.Min(min, point), Vector3.Max(max, point));

    public void Encapsulate(Bounds bounds)
    {
        Encapsulate(bounds.min);
        Encapsulate(bounds.max);
    }

    public void Expand(float amount) => extents += Vector3.one * (amount / 2);
    public readonly bool Contains(Vector3 point) =>
        Vector3.Min(min, point).Equals(min) && Vector3.Max(max, point).Equals(max);

    public static bool operator ==(Bounds a, Bounds b) => a.center == b.center && a.extents == b.extents;
    public static bool operator !=(Bounds a, Bounds b) => !(a == b);
    public readonly bool Equals(Bounds other) => center.Equals(other.center) && extents.Equals(other.extents);
    public override readonly bool Equals(object? other) => other is Bounds b && Equals(b);
    public override readonly int GetHashCode() => HashCode.Combine(center, extents);
}

public struct LayerMask
{
    public int value { get; set; }
    public static implicit operator int(LayerMask mask) => mask.value;
    public static implicit operator LayerMask(int value) => new() { value = value };
}
