using System.Collections;
using UnityEngine;
using UnityShim.Assets;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityEditor;

public enum SerializedPropertyType
{
    Generic = -1, Integer, Boolean, Float, String, Color, ObjectReference, LayerMask, Enum, Vector2, Vector3, Vector4,
    Rect, ArraySize, Character, AnimationCurve, Bounds, Gradient, Quaternion,
}

/// <summary>A copy of an object's YAML that tools edit and then apply.</summary>
public sealed class SerializedObject : IDisposable
{
    private YamlNode root = null!;

    public SerializedObject(Object target)
    {
        targetObject = target;
        Update();
    }

    public SerializedObject(Object[] targets) : this(targets[0]) { }

    public Object targetObject { get; }
    public Object[] targetObjects => [targetObject];
    public bool hasModifiedProperties { get; internal set; }

    public void Update()
    {
        (targetObject as IScript)?.WriteFields();
        root = targetObject.Node.Clone();
        hasModifiedProperties = false;
    }
    public bool UpdateIfRequiredOrScript()
    {
        Update();
        return true;
    }

    public SerializedProperty? FindProperty(string path) => GetIterator().FindPropertyRelative(path);
    public SerializedProperty GetIterator() => new(this, "", "", root, isRoot: true);

    public bool ApplyModifiedProperties() => ApplyModifiedPropertiesWithoutUndo();

    public bool ApplyModifiedPropertiesWithoutUndo()
    {
        if (!hasModifiedProperties)
            return false;
        targetObject.Node.Entries.Clear();
        targetObject.Node.Entries.AddRange(root.Clone().Entries);
        targetObject.MarkDirty();
        (targetObject as Material)?.ForgetProperties();
        (targetObject as IScript)?.ReadFields();
        hasModifiedProperties = false;
        return true;
    }

    public void Dispose() { }
}

/// <summary>A place in a <see cref="SerializedObject"/>. Moving on makes it another place.</summary>
public sealed class SerializedProperty : IDisposable, IEnumerable
{
    private readonly SerializedObject owner;
    private YamlNode node;
    private bool isRoot;
    /// <summary>What <see cref="Next"/> has yet to visit, nearest last.</summary>
    private readonly Stack<SerializedProperty> ahead = new();

    internal SerializedProperty(SerializedObject owner, string path, string name, YamlNode node, bool isRoot = false) =>
        (this.owner, propertyPath, this.name, this.node, this.isRoot) = (owner, path, name, node, isRoot);

    public string propertyPath { get; private set; }
    public string name { get; private set; }
    public SerializedObject serializedObject => owner;

    /// <summary>Items of a list are called by their first text, as in the inspector.</summary>
    public string displayName =>
        IsPair(node) ? node.Entries[0].Key
        : node.Kind == YamlKind.Map && node.Entries.Count > 0 && node.Entries[0].Value is { Kind: YamlKind.Scalar, Text.Length: > 0 } first ? first.Text
        : ObjectNames.NicifyVariableName(name);

    public SerializedPropertyType propertyType => node.Kind switch
    {
        YamlKind.Scalar when long.TryParse(node.Text, out _) => SerializedPropertyType.Integer,
        YamlKind.Scalar when float.TryParse(node.Text, System.Globalization.CultureInfo.InvariantCulture, out _) => SerializedPropertyType.Float,
        YamlKind.Scalar => SerializedPropertyType.String,
        YamlKind.Map when IsReference(node) => SerializedPropertyType.ObjectReference,
        YamlKind.Map when node.Find("r") is not null && node.Find("a") is not null => SerializedPropertyType.Color,
        YamlKind.Map when node.Find("w") is not null => SerializedPropertyType.Vector4,
        YamlKind.Map when node.Find("z") is not null => SerializedPropertyType.Vector3,
        YamlKind.Map when node.Find("x") is not null => SerializedPropertyType.Vector2,
        _ => SerializedPropertyType.Generic,
    };

    private static bool IsReference(YamlNode node) => node.Target is not null || node.Find("fileID") is not null;
    /// <summary>Unity saves a dictionary as a list of maps with one entry each.</summary>
    private static bool IsPair(YamlNode node) => node.Kind == YamlKind.Map && !node.IsInline && node.Entries.Count == 1;

    public bool isArray => node.Kind == YamlKind.Sequence || IsDictionary;
    private bool IsDictionary => name is "stringTagMap" && node.Kind == YamlKind.Map;

    public int arraySize
    {
        get => IsDictionary ? node.Entries.Count : node.Kind == YamlKind.Sequence ? node.Items.Count : 0;
        set
        {
            while (node.Items.Count > value)
                node.Items.RemoveAt(node.Items.Count - 1);
            while (node.Items.Count < value)
                node.Items.Add(node.Items.Count > 0 ? node.Items[^1].Clone() : YamlNode.Scalar(""));
            Changed();
        }
    }

    public SerializedProperty GetArrayElementAtIndex(int index)
    {
        var path = $"{propertyPath}.Array.data[{index}]";
        if (!IsDictionary)
            return new(owner, path, "data", node.Items[index]);
        var pair = YamlNode.Map();
        pair.Entries.Add(node.Entries[index]);
        return new(owner, path, "data", pair);
    }

    public void InsertArrayElementAtIndex(int index)
    {
        node.Items.Insert(index, index > 0 ? node.Items[index - 1].Clone() : node.Items.FirstOrDefault()?.Clone() ?? YamlNode.Scalar(""));
        Changed();
    }

    public void DeleteArrayElementAtIndex(int index)
    {
        if (IsDictionary)
            node.Entries.RemoveAt(index);
        else
            node.Items.RemoveAt(index);
        Changed();
    }

    public void ClearArray()
    {
        node.Items.Clear();
        Changed();
    }

    public SerializedProperty? FindPropertyRelative(string path)
    {
        var at = this;
        foreach (var part in path.Replace(".Array.data[", ".[", StringComparison.Ordinal).Split('.'))
        {
            var next = part.StartsWith('[') ? at.GetArrayElementAtIndex(int.Parse(part.AsSpan(1, part.Length - 2)))
                : part == "first" && IsPair(at.node) ? at.Child(part, YamlNode.Scalar(at.node.Entries[0].Key))
                : part == "second" && IsPair(at.node) ? at.Child(part, at.node.Entries[0].Value)
                : at.node.Find(part) is { } found ? at.Child(part, found)
                : null;
            if (next is null)
                return null;
            at = next;
        }
        return at;
    }

    private SerializedProperty Child(string name, YamlNode node) =>
        new(owner, propertyPath.Length == 0 ? name : $"{propertyPath}.{name}", name, node);

    private IEnumerable<SerializedProperty> Children()
    {
        if (isArray)
            return Enumerable.Range(0, arraySize).Select(GetArrayElementAtIndex);
        return node.Kind == YamlKind.Map && !IsReference(node) ? node.Entries.Select(e => Child(e.Key, e.Value)) : [];
    }

    public bool Next(bool enterChildren)
    {
        if (enterChildren || isRoot)
            foreach (var child in Children().Reverse())
                ahead.Push(child);
        isRoot = false;
        if (!ahead.TryPop(out var next))
            return false;
        (propertyPath, name, node) = (next.propertyPath, next.name, next.node);
        return true;
    }
    public bool NextVisible(bool enterChildren) => Next(enterChildren);

    public SerializedProperty Copy()
    {
        var copy = new SerializedProperty(owner, propertyPath, name, node, isRoot);
        foreach (var next in ahead.Reverse())
            copy.ahead.Push(next);
        return copy;
    }

    public IEnumerator GetEnumerator() => Children().GetEnumerator();

    private void Changed() => owner.hasModifiedProperties = true;

    private void SetText(YamlNode value)
    {
        node.Text = value.Text;
        Changed();
    }

    private void SetParts(YamlNode value)
    {
        foreach (var (part, number) in value.Entries)
            node.Set(part, number);
        Changed();
    }

    public string stringValue
    {
        get => node.Kind == YamlKind.Scalar ? node.Text : "";
        set => SetText(YamlNode.Scalar(value));
    }
    public float floatValue
    {
        get => node.AsFloat();
        set => SetText(YamlNode.Scalar(value));
    }
    public int intValue
    {
        get => (int)node.AsLong();
        set => SetText(YamlNode.Scalar(value));
    }
    public long longValue
    {
        get => node.AsLong();
        set => SetText(YamlNode.Scalar(value));
    }
    public int enumValueIndex
    {
        get => intValue;
        set => intValue = value;
    }
    public bool boolValue
    {
        get => node.AsLong() != 0;
        set => SetText(YamlNode.Scalar(value));
    }
    public Color colorValue
    {
        get => YamlValues.Color(node);
        set => SetParts(YamlValues.Of(value));
    }
    public Vector2 vector2Value
    {
        get => YamlValues.Vector2(node);
        set => SetParts(YamlValues.Of(value));
    }
    public Vector3 vector3Value
    {
        get => YamlValues.Vector3(node);
        set => SetParts(YamlValues.Of(value));
    }
    public Vector4 vector4Value
    {
        get => YamlValues.Vector4(node);
        set => SetParts(YamlValues.Of(value));
    }
    public Quaternion quaternionValue
    {
        get => YamlValues.Quaternion(node);
        set => SetParts(YamlValues.Of(value));
    }

    public Object? objectReferenceValue
    {
        get => owner.targetObject.Resolve(node, typeof(Object));
        set
        {
            node.Entries.Clear();
            node.Target = value == null ? YamlNode.NoTarget : value;
            Changed();
        }
    }
    public int objectReferenceInstanceIDValue =>
        objectReferenceValue is { } found ? found.GetInstanceID() : (int)node.Long("fileID");

    public void Dispose() { }
}
