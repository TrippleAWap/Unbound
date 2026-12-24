using System.Collections.Concurrent;
using UnityShim.Assets;
using UnityShim.Yaml;

namespace UnityEngine;

[Flags]
public enum HideFlags
{
    None = 0,
    HideInHierarchy = 1,
    HideInInspector = 2,
    DontSaveInEditor = 4,
    NotEditable = 8,
    DontSaveInBuild = 16,
    DontUnloadUnusedAsset = 32,
    DontSave = 52,
    HideAndDontSave = 61,
}

/// <summary>Anything Unity saves. What it holds is kept as the YAML of its file, so fields the shim
/// doesn't know survive.</summary>
public class Object
{
    private static int lastInstanceId;

    private YamlNode? node;
    private int instanceId;
    private bool isDestroyed;

    public Object() { }

    internal AssetFile? File { get; set; }
    internal long FileId { get; set; }
    internal int ClassId { get; private set; }

    internal YamlNode Node
    {
        get
        {
            if (node is null)
            {
                ClassId = ObjectTypes.IdOf(GetType());
                node = NewNode();
            }
            return node;
        }
    }

    internal void Bind(int classId, YamlNode body, AssetFile? file, long fileId) =>
        (ClassId, node, File, FileId) = (classId, body, file, fileId);

    /// <summary>What the object was saved with, and defaults for what it was saved without, as older versions of Unity do.</summary>
    internal YamlNode CompleteCopy()
    {
        var copy = Node.Clone();
        foreach (var (key, value) in NewNode().Entries)
            if (copy.Find(key) is null)
                copy.Add(key, value);
        return copy;
    }

    /// <summary>The fields a new object of this class has.</summary>
    private protected virtual YamlNode NewNode()
    {
        var made = YamlNode.Map();
        made.Add("m_ObjectHideFlags", YamlNode.Scalar(0));
        made.Add("m_Name", YamlNode.Scalar(""));
        return made;
    }

    /// <summary>Takes over what an object holds besides its YAML.</summary>
    private protected virtual void CopyContentFrom(Object other) { }

    /// <summary>Reads what is still only in the file, before leaving it.</summary>
    internal virtual void LeaveFile() { }

    /// <summary>An object like this one, in no file.</summary>
    internal Object Duplicate()
    {
        var made = this is IScript
            ? Scripts.Construct(GetType())
            : (Object)System.Runtime.CompilerServices.RuntimeHelpers.GetUninitializedObject(GetType());
        made.Bind(ClassId, Node.Clone(), null, 0);
        made.CopyContentFrom(this);
        return made;
    }

    internal void MarkDestroyed() => isDestroyed = true;

    internal int DirtyCount { get; private set; }

    internal void MarkDirty()
    {
        DirtyCount++;
        if (File is not null)
            File.IsDirty = true;
    }

    internal void SetField(string key, YamlNode value)
    {
        Node.Set(key, value);
        MarkDirty();
    }

    internal T? GetReference<T>(string key) where T : Object => Resolve<T>(Node.Find(key));

    internal void SetReference(string key, Object? target) => SetField(key, YamlNode.Reference(target));

    internal T? Resolve<T>(YamlNode? reference) where T : Object => Resolve(reference, typeof(T)) as T;

    internal Object? Resolve(YamlNode? reference, Type expected)
    {
        if (reference is not { Kind: YamlKind.Map })
            return null;
        if (reference.Target is null)
        {
            var guid = reference.String("guid");
            var id = reference.Long("fileID");
            var file = guid.Length == 0 ? File : AssetStore.Load(guid);
            var found = id == 0 ? null : file?.Find(id, expected);
            // A reference that leads nowhere is kept as it is: the asset may just not be here.
            if (found is null)
                return null;
            reference.Target = found;
        }
        return reference.Target is Object { isDestroyed: false } target ? target : null;
    }

    public virtual string name
    {
        get => Node.String("m_Name");
        set => SetField("m_Name", YamlNode.Scalar(value ?? ""));
    }

    public HideFlags hideFlags
    {
        get => (HideFlags)Node.Int("m_ObjectHideFlags");
        set => SetField("m_ObjectHideFlags", YamlNode.Scalar((int)value));
    }

    private static readonly ConcurrentDictionary<int, WeakReference<Object>> ById = new();

    public int GetInstanceID()
    {
        if (instanceId == 0)
        {
            instanceId = Interlocked.Decrement(ref lastInstanceId);
            ById[instanceId] = new(this);
        }
        return instanceId;
    }

    internal static Object? OfInstanceID(int id) =>
        ById.TryGetValue(id, out var found) && found.TryGetTarget(out var target) && !target.isDestroyed ? target : null;

    public static void Destroy(Object? target) => DestroyImmediate(target);
    public static void Destroy(Object? target, float delay) => DestroyImmediate(target);
    public static void DestroyImmediate(Object? target) => DestroyImmediate(target, false);

    public static void DestroyImmediate(Object? target, bool allowDestroyingAssets)
    {
        if (target is null || target.isDestroyed)
            return;
        target.OnDestroying();
        target.File?.Remove(target);
        target.isDestroyed = true;
    }

    private protected virtual void OnDestroying() { }

    public static void DontDestroyOnLoad(Object target) { }

    public static T Instantiate<T>(T original) where T : Object => (T)Cloning.Clone(original);
    public static Object Instantiate(Object original) => Cloning.Clone(original);

    public static T Instantiate<T>(T original, Transform? parent) where T : Object =>
        Instantiate(original, parent, false);

    public static T Instantiate<T>(T original, Transform? parent, bool worldPositionStays) where T : Object
    {
        var copy = Instantiate(original);
        var placed = copy is GameObject o ? o.transform : (copy as Component)?.transform;
        placed?.SetParent(parent, worldPositionStays);
        return copy;
    }

    public static T[] FindObjectsOfType<T>() where T : Object => FindObjectsOfType<T>(false);
    public static T[] FindObjectsOfType<T>(bool includeInactive) where T : Object =>
        FindObjectsOfType(typeof(T), includeInactive).Cast<T>().ToArray();
    public static Object[] FindObjectsOfType(Type type) => FindObjectsOfType(type, false);
    public static Object[] FindObjectsOfType(Type type, bool includeInactive)
    {
        var all = SceneManagement.SceneManager.GetActiveScene().GetRootGameObjects();
        Object[] found = type == typeof(GameObject)
            ? all.SelectMany(r => r.GetComponentsInChildren<Transform>(includeInactive)).Select(t => t.gameObject).ToArray()
            : all.SelectMany(r => r.GetComponentsInChildren(type, includeInactive)).ToArray();
        // Callers cast the array to the type they asked for.
        var typed = (Object[])Array.CreateInstance(type, found.Length);
        found.CopyTo(typed, 0);
        return typed;
    }
    public static T? FindObjectOfType<T>() where T : Object => FindObjectsOfType<T>().FirstOrDefault();

    public static bool operator ==(Object? a, Object? b)
    {
        var (isGoneA, isGoneB) = (a is null || a.isDestroyed, b is null || b.isDestroyed);
        return isGoneA || isGoneB ? isGoneA && isGoneB : ReferenceEquals(a, b);
    }

    public static bool operator !=(Object? a, Object? b) => !(a == b);
    public static implicit operator bool(Object? target) => target != null;

    public override bool Equals(object? other) => other is null ? this == null : other is Object o && this == o;
    public override int GetHashCode() => GetInstanceID();
    public override string ToString() => this == null ? "null" : $"{name} ({GetType().FullName})";
}
