using System.Buffers.Binary;
using System.Text.Json;
using UnityEngine;
using UnityShim.Yaml;

namespace UnityShim.Assets;

/// <summary>What the program that started the worker does for tools: draw pictures with a graphics
/// card, compress them, read files of them, and build avatars.</summary>
public static class GraphicsCard
{
    /// <summary>More would fill the card's memory; atlases are drawn from one picture at a time.</summary>
    private const int MostPictures = 8;

    private static readonly JsonSerializerOptions Json = new(JsonSerializerDefaults.Web);
    private static readonly List<(Texture2D Texture, int Id, int Version)> Shown = [];
    private static int lastId;

    /// <summary>Takes a command, answers with bytes. Commands are JSON after its length, then bytes.</summary>
    public static Func<byte[], byte[]> Run { get; set; } =
        _ => throw new MissingApiException("there is no graphics card here");

    /// <summary>The first byte of an answer tells whether it worked; the rest is the result or why not.</summary>
    private static byte[] Do(object command, ReadOnlySpan<byte> bytes = default)
    {
        var text = JsonSerializer.SerializeToUtf8Bytes(command, Json);
        var message = new byte[4 + text.Length + bytes.Length];
        BinaryPrimitives.WriteInt32LittleEndian(message, text.Length);
        text.CopyTo(message.AsSpan(4));
        bytes.CopyTo(message.AsSpan(4 + text.Length));
        var answer = Run(message);
        return answer is [1, ..] ? answer[1..] : throw new MissingApiException($"drawing failed: {VirtualFiles.Text(answer[1..])}");
    }

    internal static int NewId() => ++lastId;

    private static object Sampling(Texture texture) => new
    {
        filter = (int)texture.filterMode,
        wrap = new[] { (int)texture.wrapModeU, (int)texture.wrapModeV },
        aniso = texture.anisoLevel,
    };

    private static string Texels(bool isHalf, bool isSrgb) => isHalf ? "half" : isSrgb ? "srgb" : "linear";

    /// <summary>The number the card knows a texture by, once it has it.</summary>
    private static int? Show(Texture? texture)
    {
        if (texture is null)
            return null;
        if (texture is RenderTexture canvas)
            return canvas.Canvas;
        if (texture is not Texture2D picture)
            throw new MissingApiException($"{texture.GetType().Name}s can't be drawn from here");
        var known = Shown.FindIndex(s => s.Texture == picture);
        if (known >= 0 && Shown[known].Version == picture.Version)
            return Shown[known].Id;
        if (known >= 0)
            ForgetShown(known);
        else if (Shown.Count == MostPictures)
            ForgetShown(0);
        var id = NewId();
        var isHalf = picture.HasFloats;
        var command = new
        {
            @do = "show", id, picture.width, picture.height, texels = Texels(isHalf, picture.isDataSRGB),
            mipmaps = picture.mipmapCount > 1, sampling = Sampling(picture),
        };
        Do(command, isHalf ? picture.Halves() : picture.Rgba());
        Shown.Add((picture, id, picture.Version));
        return id;
    }

    private static void ForgetShown(int index)
    {
        Forget(Shown[index].Id);
        Shown.RemoveAt(index);
    }

    internal static void Forget(int id) => Do(new { @do = "forget", id });

    internal static void Stretch(RenderTexture canvas, int id, Color fill) => Do(new
    {
        @do = "stretch", id, canvas.width, canvas.height, texels = Texels(canvas.HasFloats, canvas.isDataSRGB),
        sampling = Sampling(canvas), fill = new[] { fill.r, fill.g, fill.b, fill.a },
    });

    internal static byte[] Read(int canvas) => Do(new { @do = "read", id = canvas });

    /// <summary>Paints over a canvas; without a material, copies the source.</summary>
    internal static void Paint(RenderTexture canvas, Texture? source, Material? material, int pass, Vector4 placement)
    {
        var textures = new Dictionary<string, int>(StringComparer.Ordinal);
        var vectors = new Dictionary<string, float[]>(StringComparer.Ordinal);
        if (material is not null)
            foreach (var name in material.GetTexturePropertyNames())
            {
                var placed = material.GetVector(name + "_ST");
                vectors[name + "_ST"] = [placed.x, placed.y, placed.z, placed.w];
                if (name != "_MainTex" && Show(material.GetTexture(name)) is { } id)
                    textures[name] = id;
            }
        vectors["_MainTex_ST"] = [placement.x, placement.y, placement.z, placement.w];
        if (Show(source) is { } main)
            textures["_MainTex"] = main;
        foreach (var (name, value) in material?.Vectors ?? [])
            vectors[name] = [value.r, value.g, value.b, value.a];
        Do(new
        {
            @do = "paint", id = canvas.Canvas, shader = material is null ? "" : material.shader.SourceText,
            pass = pass < 0 ? (int?)null : pass, keywords = material?.shaderKeywords ?? [],
            floats = material?.FloatValues ?? [], vectors, matrices = material?.Matrices ?? [], textures,
        });
    }

    /// <summary>All mips of a picture in a format cards read, largest first.</summary>
    internal static byte[] Encode(Texture2D picture) => Do(
        new
        {
            @do = "encode", picture.width, picture.height, format = (int)picture.format,
            mipmaps = picture.mipmapCount, srgb = picture.isDataSRGB,
        },
        picture.Rgba());

    /// <summary>RGBA pixels of the largest mip.</summary>
    internal static byte[] Decode(int width, int height, TextureFormat format, ReadOnlySpan<byte> encoded) =>
        Do(new { @do = "decode", width, height, format = (int)format }, encoded);

    /// <summary>The format an importer gives an image file.</summary>
    /// <summary>The Avatar of a hierarchy; none if it lacks bones a human needs.</summary>
    internal static YamlNode? BuildAvatar(Transform root, HumanDescription? human)
    {
        var nodes = new List<object>();
        Visit(root, null);
        var command = new
        {
            @do = "rig", nodes,
            human = human is not { } d ? null : new
            {
                bones = d.human.Select(b => new
                {
                    human = b.humanName, bone = b.boneName,
                    limit = b.limit.useDefaultValues ? null
                        : new { min = Floats(b.limit.min), max = Floats(b.limit.max), center = Floats(b.limit.center) },
                }),
                skeleton = d.skeleton.Select(b => Placed(b.name, null, b.position, b.rotation, b.scale)),
                armTwist = d.upperArmTwist, forearmTwist = d.lowerArmTwist, upperLegTwist = d.upperLegTwist,
                legTwist = d.lowerLegTwist, d.armStretch, d.legStretch, d.feetSpacing, translations = d.hasTranslationDoF,
            },
        };
        try
        {
            return YamlReader.ReadMap(VirtualFiles.Text(Do(command))).Find("Avatar");
        }
        catch (MissingApiException e)
        {
            Debug.LogError($"Avatar of {root.name}: {e.Message}");
            return null;
        }

        void Visit(Transform t, int? parent)
        {
            var index = nodes.Count;
            nodes.Add(Placed(t.name, parent, t.localPosition, t.localRotation, t.localScale));
            foreach (Transform child in t)
                Visit(child, index);
        }
    }

    private static object Placed(string name, int? parent, Vector3 position, Quaternion rotation, Vector3 scale) => new
    {
        name, parent, position = Floats(position), rotation = new[] { rotation.x, rotation.y, rotation.z, rotation.w },
        scale = Floats(scale),
    };

    private static float[] Floats(Vector3 v) => [v.x, v.y, v.z];

    internal static TextureFormat FormatOf(string guid) =>
        (TextureFormat)BinaryPrimitives.ReadInt32LittleEndian(Do(new { @do = "format", guid }));

    /// <summary>All mips an importer makes of an image file.</summary>
    internal static byte[] LevelsOf(string guid) => Do(new { @do = "levels", guid });

    /// <summary>Reads an image file.</summary>
    internal static (int Width, int Height, byte[] Rgba) Open(byte[] file)
    {
        var read = Do(new { @do = "open" }, file);
        return (BinaryPrimitives.ReadInt32LittleEndian(read), BinaryPrimitives.ReadInt32LittleEndian(read.AsSpan(4)), read[8..]);
    }
}
