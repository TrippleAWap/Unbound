using UnityEngine;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityShim.Assets;

/// <summary>A file of the project and the objects in it, which are made when something asks for them.</summary>
public sealed class AssetFile
{
    private sealed class Entry
    {
        public required YamlDocument Document { get; set; }
        public Object? Object { get; set; }
    }

    // Unity numbers objects at random; these only have to differ within their file.
    private const long FirstNewId = 7_100_000_000_000_000_000;

    private readonly List<Entry> entries = [];
    private readonly Dictionary<long, Entry> byId = [];
    /// <summary>Objects of a file that isn't Unity's YAML, by ID and by how they were asked for.</summary>
    private readonly Dictionary<(long, Type), Object> imported = [];
    private Object? scripted;
    private long nextId = FirstNewId;

    private AssetFile(string guid, string path) => (Guid, Path) = (guid, path);

    public string Guid { get; }
    public string Path { get; set; }
    /// <summary>Whether objects are saved in it, unlike in an image or a script.</summary>
    public bool IsNative { get; private init; }
    public bool IsDirty { get; set; }
    /// <summary>Whether a tool made it, rather than the avatar's maker.</summary>
    public bool IsMade { get; private init; }

    /// <summary>The mesh of a file that holds nothing else.</summary>
    internal UnityEngine.Mesh? OnlyMesh => entries is [{ Document.ClassId: ObjectTypes.Mesh } only] ? ObjectOf(only) as Mesh : null;

    /// <summary>Meshes that tools made or changed, in the order they were added.</summary>
    internal IEnumerable<Mesh> ChangedMeshes => entries.Select(e => e.Object).OfType<Mesh>().Where(m => m.IsChanged || (IsDirty && m == OnlyMesh)).ToList();

    public static AssetFile Create(string guid, string path) => new(guid, path) { IsNative = true, IsDirty = true, IsMade = true };

    public static AssetFile Open(string guid, string path)
    {
        if (!ImportedAssets.IsNative(path))
            return new(guid, path);
        var file = new AssetFile(guid, path) { IsNative = true };
        var content = VirtualFiles.Read(path);
        if (MeshFile.Is(content))
        {
            file.AddEntry(new() { Document = MeshFile.Outline(content) });
            return file;
        }
        foreach (var document in YamlReader.ReadDocuments(VirtualFiles.Text(content)))
            file.AddEntry(new() { Document = document });
        return file;
    }

    public Object? MainObject => IsNative ? NativeMainObject() : Import(ImportedAssets.MainId(Path), typeof(Object));

    private Object? NativeMainObject()
    {
        if (entries.Count == 0)
            return null;
        // A prefab's main object is its root; other files have theirs first or under a round ID.
        var main = Path.EndsWith(".prefab", StringComparison.OrdinalIgnoreCase)
            ? entries.Find(e => e.Document.ClassId == ObjectTypes.Transform && IsRoot(e.Document.Body))
            : entries.Find(e => e.Document.FileId == e.Document.ClassId * 100_000L);
        var found = ObjectOf(main ?? entries[0]);
        return found is Component component ? component.gameObject : found;
    }

    private static bool IsRoot(YamlNode transform) => transform.Find("m_Father")?.Long("fileID") is null or 0;

    public IEnumerable<Object> Objects =>
        IsNative ? entries.ToArray().Select(ObjectOf) : MainObject is { } main ? [main] : [];

    /// <summary>The object with an ID. <paramref name="expected"/>: what it must be when the file can't say.</summary>
    public Object? Find(long id, Type expected)
    {
        if (!IsNative)
            return Import(id, expected);
        return byId.TryGetValue(id, out var entry) ? ObjectOf(entry) : null;
    }

    public void Add(Object target)
    {
        target.File?.Remove(target);
        while (byId.ContainsKey(nextId))
            nextId++;
        var isMain = entries.Count == 0 && target is not Component;
        target.FileId = isMain ? target.ClassId * 100_000L : nextId++;
        target.File = this;
        AddEntry(new() { Document = DocumentOf(target), Object = target });
        IsDirty = true;
    }

    public void Remove(Object target)
    {
        if (!byId.Remove(target.FileId, out var entry))
            return;
        target.LeaveFile();
        entries.Remove(entry);
        IsDirty = true;
    }

    public void RemoveAll()
    {
        foreach (var target in Objects.ToList())
            target.MarkDestroyed();
        entries.Clear();
        byId.Clear();
    }

    /// <summary>Objects that something asked for.</summary>
    internal IEnumerable<Object> LoadedObjects => entries.Select(e => e.Object).OfType<Object>().ToList();

    internal bool IsEmpty => entries.Count == 0;
    internal bool IsSingle => entries.Count == 1;

    internal void KeepOnly(UsedObjects used)
    {
        entries.RemoveAll(e => e.Object is null || !used.Contains(e.Object));
        byId.Clear();
        foreach (var entry in entries)
            byId[entry.Document.FileId] = entry;
    }

    /// <summary>Writes scripts' fields back; tells whether the file differs from when it was opened.</summary>
    public bool Update()
    {
        foreach (var entry in entries)
            if (entry.Object is IScript script && script.WriteFields())
                IsDirty = true;
        return IsDirty;
    }

    /// <summary>The file as YAML. All it refers to has to be in a file.</summary>
    public byte[] ToYaml()
    {
        foreach (var entry in entries)
        {
            if (entry.Object is { } target)
                entry.Document = DocumentOf(target);
            SpellReferences(entry.Document.Body);
        }
        return YamlWriter.Write(entries.Select(e => e.Document));
    }

    private void SpellReferences(YamlNode node)
    {
        switch (node.Kind)
        {
            case YamlKind.Sequence when node.IsUnread:
                break;
            case YamlKind.Sequence:
                foreach (var item in node.Items)
                    SpellReferences(item);
                break;
            case YamlKind.Map when node.Target is not null:
                Spell(node, node.Target as Object);
                break;
            case YamlKind.Map:
                foreach (var (_, value) in node.Entries)
                    SpellReferences(value);
                break;
        }
    }

    private void Spell(YamlNode node, Object? target)
    {
        node.Entries.Clear();
        if (target == null)
        {
            node.Add("fileID", YamlNode.Scalar(0));
            return;
        }
        if (target.File is null)
            throw new InvalidOperationException($"{target.GetType().Name} {target.name} is in no file");
        node.Add("fileID", YamlNode.Scalar(target.FileId));
        if (target.File == this)
            return;
        node.Add("guid", YamlNode.Scalar(target.File.Guid));
        node.Add("type", YamlNode.Scalar(target.File.IsNative ? 2 : 3));
    }

    private static YamlDocument DocumentOf(Object target) =>
        new(target.ClassId, target.FileId, false, ObjectTypes.NameOf(target.ClassId), target.Node);

    private void AddEntry(Entry entry)
    {
        entries.Add(entry);
        byId[entry.Document.FileId] = entry;
    }

    private Object ObjectOf(Entry entry) =>
        entry.Object ??= ObjectTypes.Load(entry.Document, this, made => entry.Object = made);

    private Object? Import(long id, Type expected)
    {
        if (ImportedAssets.HasImporter(Path))
            return scripted ??= ImportedAssets.RunImporter(this, id);
        if (id == ImportedAssets.MainId(Path))
            expected = ImportedAssets.TypeOf(Path);
        else if (id == ImportedAssets.CubemapId)
            expected = typeof(Cubemap);
        if (imported.TryGetValue((id, expected), out var known))
            return known;
        var made = ImportedAssets.Load(this, id, expected);
        if (made is not null)
            imported[(id, expected)] = made;
        return made;
    }
}
