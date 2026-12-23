namespace UnityEngine.Rendering;

public enum ShaderPropertyType { Color, Vector, Float, Range, Texture, Int }

[Flags]
public enum ShaderPropertyFlags
{
    None = 0,
    HideInInspector = 1,
    PerRendererData = 2,
    NoScaleOffset = 4,
    Normal = 8,
    HDR = 16,
    Gamma = 32,
    NonModifiableTextureData = 64,
    MainTexture = 128,
    MainColor = 256,
}

public enum TextureDimension { Unknown = -1, None, Any, Tex2D, Tex3D, Cube, Tex2DArray, CubeArray }
public enum CullMode { Off, Front, Back }
public enum BlendMode
{
    Zero, One, DstColor, SrcColor, OneMinusDstColor, SrcAlpha, OneMinusSrcColor, DstAlpha, OneMinusDstAlpha,
    SrcAlphaSaturate, OneMinusSrcAlpha,
}
public enum BlendOp { Add, Subtract, ReverseSubtract, Min, Max }
public enum CompareFunction { Disabled, Never, Less, Equal, LessEqual, Greater, NotEqual, GreaterEqual, Always }
public enum StencilOp { Keep, Zero, Replace, IncrementSaturate, DecrementSaturate, Invert, IncrementWrap, DecrementWrap }
[Flags]
public enum ColorWriteMask { Alpha = 1, Blue = 2, Green = 4, Red = 8, All = 15 }
public enum RenderQueue { Background = 1000, Geometry = 2000, AlphaTest = 2450, GeometryLast = 2500, Transparent = 3000, Overlay = 4000 }
public enum ShadowCastingMode { Off, On, TwoSided, ShadowsOnly }
public enum LightProbeUsage { Off, BlendProbes, UseProxyVolume = 2, CustomProvided = 4 }
public enum ReflectionProbeUsage { Off, BlendProbes, BlendProbesAndSkybox, Simple }
public enum IndexFormat { UInt16, UInt32 }
public enum PassType
{
    Normal, Vertex, VertexLM, ForwardBase = 4, ForwardAdd, LightPrePassBase, LightPrePassFinal, ShadowCaster,
    Deferred = 10, Meta, MotionVectors, ScriptableRenderPipeline, ScriptableRenderPipelineDefaultUnlit, GrabPass,
}

public class RenderPipelineAsset : ScriptableObject { }

/// <summary>VRChat renders with the built-in pipeline, which has no asset.</summary>
public static class GraphicsSettings
{
    public static RenderPipelineAsset? renderPipelineAsset => null;
    public static RenderPipelineAsset? currentRenderPipeline => null;
    public static RenderPipelineAsset? defaultRenderPipeline => null;
}

public struct LocalKeyword(Shader shader, string name)
{
    public string name { get; } = name;
    public bool isValid => shader != null;
    public override readonly string ToString() => name;
}

public enum GraphicsDeviceType { Direct3D11 = 2, Null = 4, Direct3D12 = 18, Vulkan = 21 }
