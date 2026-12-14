// Dev-only reference shader: property kinds and attributes, tags, render-state commands
// (literal and [property]), per-pass #pragma target, a ShadowCaster and a Meta pass, so the
// parsed form Unity writes for each can be read back (see tools/unity-ref/README.md).
Shader "Ref/State"
{
    Properties
    {
        [MainTexture] _MainTex ("Texture", 2D) = "white" {}
        [MainColor] [HDR] _Color ("Color", Color) = (1, 0.5, 0.25, 1)
        [NoScaleOffset] [Normal] _BumpMap ("Normal", 2D) = "bump" {}
        [HideInInspector] _Hidden ("Hidden", Float) = 3
        [PerRendererData] _PerRenderer ("PerRenderer", Vector) = (1, 2, 3, 4)
        [Gamma] _GammaF ("Gamma", Range(0, 2)) = 0.5
        [Header(Section)] [Space(10)] [Toggle(_FEATURE_ON)] _Feature ("Feature", Float) = 0
        [Enum(UnityEngine.Rendering.CullMode)] _Cull ("Cull", Float) = 1
        [Enum(UnityEngine.Rendering.CompareFunction)] _ZTest ("ZTest", Float) = 6
        [Enum(UnityEngine.Rendering.BlendMode)] _Src ("Src", Float) = 5
        [Enum(UnityEngine.Rendering.BlendMode)] _Dst ("Dst", Float) = 10
        _Stencil ("Stencil Ref", Integer) = 7
        _LegacyInt ("Legacy Int", Int) = 4
        _Volume ("Volume", 3D) = "gray" {}
        _Cube ("Cube", Cube) = "" {}
        _Array ("Array", 2DArray) = "" {}
        [NonModifiableTextureData] _Locked ("Locked", 2D) = "black" {}
    }
    CGINCLUDE
    #include "UnityCG.cginc"
    float4 _Color;
    float4 vert(float4 v : POSITION) : SV_POSITION { return UnityObjectToClipPos(v); }
    float4 frag() : SV_Target { return _Color; }
    ENDCG

    SubShader
    {
        Tags { "Queue"="Transparent+1" "RenderType"="Transparent" "IgnoreProjector"="True" "DisableBatching"="True" "ForceNoShadowCasting"="True" "PreviewType"="Plane" "CanUseSpriteAtlas"="False" "MyTag"="Value" }
        LOD 250
        ZWrite Off

        Pass
        {
            Name "Literal"
            Tags { "LightMode"="ForwardBase" }
            Cull Off ZTest Always
            Blend SrcAlpha OneMinusSrcAlpha
            ColorMask RGB
            Offset -1, -2
            AlphaToMask On
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma target 3.5
            ENDCG
        }
        Pass
        {
            Name "Props"
            Tags { "LightMode"="ForwardAdd" }
            Cull [_Cull]
            ZTest [_ZTest]
            ZWrite On
            Blend [_Src] [_Dst], One Zero
            BlendOp RevSub, Max
            Stencil
            {
                Ref [_Stencil]
                ReadMask 7
                WriteMask 1
                Comp Equal
                Pass Replace
                Fail Zero
                ZFail IncrSat
            }
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma target 4.0
            ENDCG
        }
        Pass
        {
            Tags { "LightMode"="Always" }
            Blend 1 One One
            Blend 2 Zero SrcColor, DstAlpha OneMinusDstAlpha
            ColorMask 0 3
            ZClip False
            Conservative True
            Stencil
            {
                Ref 2
                CompFront Less
                PassFront Invert
                CompBack Greater
                FailBack DecrWrap
            }
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma target 4.5
            ENDCG
        }
        Pass
        {
            Name "ShadowCaster"
            Tags { "LightMode"="ShadowCaster" }
            Lighting On
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma target 5.0
            ENDCG
        }
        Pass
        {
            Name "META"
            Tags { "LightMode"="Meta" }
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma target 4.6
            ENDCG
        }
    }
    CustomEditor "RefStateEditor"
}
