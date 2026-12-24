using System.Globalization;
using UnityEngine;

namespace UnityShim.Assets;

/// <summary>Saves textures that tools made as images, for the avatar's importer to compress.</summary>
internal static class ImageFile
{
    private const int LargestSide = 16384;

    public static void Save(Texture2D texture, string path)
    {
        VirtualFiles.Write(path, texture.ToPng());
        VirtualFiles.WriteText(path + ".meta", MetaOf(texture, AssetStore.GuidOf(path)));
    }

    private static string MetaOf(Texture2D t, string guid) => string.Create(CultureInfo.InvariantCulture, $"""
        fileFormatVersion: 2
        guid: {guid}
        TextureImporter:
          serializedVersion: 12
          mipmaps:
            mipMapMode: 0
            enableMipMap: {(t.mipmapCount > 1 ? 1 : 0)}
            sRGBTexture: {(t.isDataSRGB ? 1 : 0)}
          isReadable: {(t.isReadable ? 1 : 0)}
          streamingMipmaps: {(t.streamingMipmaps ? 1 : 0)}
          streamingMipmapsPriority: {t.streamingMipmapsPriority}
          maxTextureSize: {LargestSide}
          textureSettings:
            serializedVersion: 2
            filterMode: {(int)t.filterMode}
            aniso: {t.anisoLevel}
            mipBias: {t.mipMapBias}
            wrapU: {(int)t.wrapModeU}
            wrapV: {(int)t.wrapModeV}
            wrapW: {(int)t.wrapModeW}
          nPOTScale: 0
          alphaUsage: 1
          alphaIsTransparency: 0
          textureType: 0
          textureShape: 1
          platformSettings:
          - serializedVersion: 3
            buildTarget: DefaultTexturePlatform
            maxTextureSize: {LargestSide}
            textureFormat: -1
            textureCompression: 1
            overridden: 0
          - serializedVersion: 3
            buildTarget: Standalone
            maxTextureSize: {LargestSide}
            textureFormat: {(int)t.format}
            textureCompression: {(PixelFormats.Of(t.format).IsCompressed ? 1 : 0)}
            overridden: 1

        """);
}
