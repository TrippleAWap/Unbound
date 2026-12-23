using System.Globalization;
using UnityEngine;
using UnityShim.Assets;
using Object = UnityEngine.Object;

namespace UnityEditor;

/// <summary>An object of the project by its file and its number in there.</summary>
public struct GlobalObjectId : IEquatable<GlobalObjectId>
{
    private const string Version = "GlobalObjectId_V1";
    private const int Imported = 1, SceneObject = 2, Native = 3;

    public int identifierType { get; private set; }
    public GUID assetGUID { get; private set; }
    public ulong targetObjectId { get; private set; }
    public ulong targetPrefabId { get; private set; }

    public static bool TryParse(string text, out GlobalObjectId id)
    {
        id = default;
        if (text.Split('-') is not [Version, var type, var guid, var target, var prefab]
            || !int.TryParse(type, NumberStyles.None, CultureInfo.InvariantCulture, out var typeNumber)
            || !ulong.TryParse(target, NumberStyles.None, CultureInfo.InvariantCulture, out var targetId)
            || !ulong.TryParse(prefab, NumberStyles.None, CultureInfo.InvariantCulture, out var prefabId))
            return false;
        id = new() { identifierType = typeNumber, assetGUID = new(guid), targetObjectId = targetId, targetPrefabId = prefabId };
        return true;
    }

    public static GlobalObjectId GetGlobalObjectIdSlow(Object? target)
    {
        if (target?.File is not { } file)
            return default;
        var type = file == UnityEngine.SceneManagement.SceneManager.Scene ? SceneObject : file.IsNative ? Native : Imported;
        return new() { identifierType = type, assetGUID = new(file.Guid), targetObjectId = unchecked((ulong)target.FileId) };
    }

    public static Object? GlobalObjectIdentifierToObjectSlow(GlobalObjectId id)
    {
        var (guid, fileId) = (id.assetGUID.ToString(), unchecked((long)id.targetObjectId));
        var expected = Scripts.TypeOf(guid, fileId) is null ? typeof(Object) : typeof(MonoScript);
        return AssetStore.Load(guid)?.Find(fileId, expected);
    }

    public readonly bool Equals(GlobalObjectId other) =>
        assetGUID == other.assetGUID && targetObjectId == other.targetObjectId && targetPrefabId == other.targetPrefabId;
    public override readonly bool Equals(object? other) => other is GlobalObjectId id && Equals(id);
    public override readonly int GetHashCode() => HashCode.Combine(assetGUID, targetObjectId, targetPrefabId);
    public override readonly string ToString() =>
        $"{Version}-{identifierType}-{(assetGUID.Empty() ? new string('0', 32) : assetGUID)}-{targetObjectId}-{targetPrefabId}";
}
