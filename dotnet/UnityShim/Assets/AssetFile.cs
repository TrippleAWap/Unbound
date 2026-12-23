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

    public static AssetFile Create(string guid, string path) => new(guid, path) { IsNative = true, IsDirty = true };

    public static AssetFile Open(string guid, string path)
    {
        if (!ImportedAssets.IsNative(path))
            return new(guid, path);
        var file = new AssetFile(guid, path) { IsNative = true };
        foreach (var document in YamlReader.ReadDocuments(VirtualFiles.ReadText(path)))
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

    /// <summary>Writes scripts' fields back; tells whether the file differs from when it was opened.</summary>
    public bool Update()
    {
        foreach (var entry in entries)
            if (entry.Object is IScript script && script.WriteFields())
                IsDirty = true;
        return IsDirty;
    }

    /// <summary>The file as YAML. Objects it refers to that are in no file go to <paramref name="adopt"/>.</summary>
    public string ToYaml(Action<Object> adopt)
    {
        // Spelling out a reference may add an object to this very file.
        for (var i = 0; i < entries.Count; i++)
        {
            var entry = entries[i];
            if (entry.Object is { } target)
                entry.Document = DocumentOf(target);
            SpellReferences(entry.Document.Body, adopt);
        }
        return YamlWriter.Write(entries.Select(e => e.Document));
    }

    private void SpellReferences(YamlNode node, Action<Object> adopt)
    {
        switch (node.Kind)
        {
            case YamlKind.Sequence:
                foreach (var item in node.Items)
                    SpellReferences(item, adopt);
                break;
            case YamlKind.Map when node.Target is not null:
                Spell(node, node.Target as Object, adopt);
                break;
            case YamlKind.Map:
                foreach (var (_, value) in node.Entries)
                    SpellReferences(value, adopt);
                break;
        }
    }

    private void Spell(YamlNode node, Object? target, Action<Object> adopt)
    {
        node.Entries.Clear();
        if (target == null)
        {
            node.Add("fileID", YamlNode.Scalar(0));
            return;
        }
        if (target.File is null)
        {
            (target as IScript)?.WriteFields();
            adopt(target);
        }
        node.Add("fileID", YamlNode.Scalar(target.FileId));
        if (target.File == this || target.File is null)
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
        if (imported.TryGetValue((id, expected), out var known))
            return known;
        var made = ImportedAssets.Load(this, id, expected);
        if (made is not null)
            imported[(id, expected)] = made;
        return made;
    }
}
