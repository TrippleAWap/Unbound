using UnityEngine;

namespace UnityShim.Yaml;

/// <summary>Unity's value types as they are written.</summary>
internal static class YamlValues
{
    public static YamlNode Of(Vector2 v) => YamlNode.Vector(("x", v.x), ("y", v.y));
    public static YamlNode Of(Vector3 v) => YamlNode.Vector(("x", v.x), ("y", v.y), ("z", v.z));
    public static YamlNode Of(Vector4 v) => YamlNode.Vector(("x", v.x), ("y", v.y), ("z", v.z), ("w", v.w));
    public static YamlNode Of(Quaternion q) => YamlNode.Vector(("x", q.x), ("y", q.y), ("z", q.z), ("w", q.w));
    public static YamlNode Of(Color c) => YamlNode.Vector(("r", c.r), ("g", c.g), ("b", c.b), ("a", c.a));

    public static YamlNode Of(Vector2Int v) => YamlNode.Vector(("x", v.x), ("y", v.y));
    public static YamlNode Of(Vector3Int v) => YamlNode.Vector(("x", v.x), ("y", v.y), ("z", v.z));
    public static YamlNode Of(Rect r) => YamlNode.Vector(("x", r.x), ("y", r.y), ("width", r.width), ("height", r.height));
    public static YamlNode Of(RectInt r) => YamlNode.Vector(("x", r.x), ("y", r.y), ("width", r.width), ("height", r.height));

    public static YamlNode Of(Bounds bounds, string center = "m_Center", string extents = "m_Extent")
    {
        var map = YamlNode.Map();
        map.Add(center, Of(bounds.center));
        map.Add(extents, Of(bounds.extents));
        return map;
    }

    public static Vector2 Vector2(YamlNode? node) => new(Part(node, "x"), Part(node, "y"));
    public static Vector3 Vector3(YamlNode? node) => new(Part(node, "x"), Part(node, "y"), Part(node, "z"));
    public static Vector4 Vector4(YamlNode? node) =>
        new(Part(node, "x"), Part(node, "y"), Part(node, "z"), Part(node, "w"));
    public static Color Color(YamlNode? node) =>
        new(Part(node, "r"), Part(node, "g"), Part(node, "b"), Part(node, "a"));
    public static Quaternion Quaternion(YamlNode? node) =>
        node is null ? UnityEngine.Quaternion.identity : new(Part(node, "x"), Part(node, "y"), Part(node, "z"), Part(node, "w"));
    public static Vector2Int Vector2Int(YamlNode? node) => new((int)Part(node, "x"), (int)Part(node, "y"));
    public static Vector3Int Vector3Int(YamlNode? node) =>
        new((int)Part(node, "x"), (int)Part(node, "y"), (int)Part(node, "z"));
    public static Rect Rect(YamlNode? node) =>
        new(Part(node, "x"), Part(node, "y"), Part(node, "width"), Part(node, "height"));
    public static RectInt RectInt(YamlNode? node) =>
        new((int)Part(node, "x"), (int)Part(node, "y"), (int)Part(node, "width"), (int)Part(node, "height"));
    public static Bounds Bounds(YamlNode? node, string center = "m_Center", string extents = "m_Extent") =>
        new(Vector3(node?.Find(center)), Vector3(node?.Find(extents)) * 2);

    private static float Part(YamlNode? node, string name) => node?.Float(name) ?? 0;
}
