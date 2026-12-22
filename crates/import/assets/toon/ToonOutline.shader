Shader "Unbound/Toon Outline"
{
    Properties
    {
        _MainTex ("Texture", 2D) = "white" {}
        _Color ("Color", Color) = (1,1,1,1)
        _Cutoff ("Alpha Cutoff", Range(0,1)) = 0.5
        [Normal] _BumpMap ("Normal Map", 2D) = "bump" {}
        _BumpScale ("Normal Strength", Float) = 1
        [Header(Shade)]
        _ShadeTexture ("Shade Texture", 2D) = "white" {}
        _ShadeColor ("Shade Color", Color) = (1,1,1,1)
        _ShadeEdge ("Shade Ends At", Range(-2,2)) = 0
        _LitEdge ("Lit Side Begins At", Range(-2,2)) = 0
        [Header(Glow)]
        _EmissionMap ("Emission", 2D) = "white" {}
        [HDR] _EmissionColor ("Emission Color", Color) = (0,0,0,1)
        _RimColor ("Rim Color", Color) = (0,0,0,1)
        _RimPower ("Rim Sharpness", Range(0,20)) = 5
        _SphereMap ("Matcap", 2D) = "black" {}
        [Toggle] _SphereMultiplies ("Matcap Multiplies", Float) = 0
        [Header(Outline)]
        _OutlineColor ("Outline Color", Color) = (0,0,0,1)
        _OutlineWidth ("Outline Width (m)", Range(0,0.05)) = 0.002
        _OutlineWidthTexture ("Outline Width Texture (G)", 2D) = "white" {}
        [Header(Rendering)]
        [Enum(UnityEngine.Rendering.CullMode)] _Cull ("Hidden Side", Float) = 2
        [Enum(UnityEngine.Rendering.BlendMode)] _SrcBlend ("Source Blend", Float) = 1
        [Enum(UnityEngine.Rendering.BlendMode)] _DstBlend ("Destination Blend", Float) = 0
        [Toggle] _ZWrite ("Depth Write", Float) = 1
    }
    SubShader
    {
        Tags { "RenderType"="Opaque" "VRCFallback"="Toon" }

        Pass
        {
            Name "BASE"
            Tags { "LightMode"="ForwardBase" }
            Cull [_Cull]
            Blend [_SrcBlend] [_DstBlend]
            ZWrite [_ZWrite]

            CGPROGRAM
            #pragma target 3.0
            #pragma vertex surface_vertex
            #pragma fragment base_pixel
            #pragma multi_compile_fwdbase nolightmap nodynlightmap nodirlightmap novertexlight
            #pragma multi_compile_fog
            #pragma multi_compile_instancing
            #pragma shader_feature_local _ _ALPHATEST_ON _ALPHABLEND_ON
            #include "Toon.cginc"
            ENDCG
        }

        Pass
        {
            Name "OUTLINE"
            Tags { "LightMode"="ForwardBase" }
            Cull Front
            Blend [_SrcBlend] [_DstBlend]
            ZWrite [_ZWrite]

            CGPROGRAM
            #pragma target 3.0
            #pragma vertex outline_vertex
            #pragma fragment outline_pixel
            #pragma multi_compile_fog
            #pragma multi_compile_instancing
            #pragma shader_feature_local _ _ALPHATEST_ON _ALPHABLEND_ON
            #include "Toon.cginc"
            ENDCG
        }
        Pass
        {
            Name "LIGHTS"
            Tags { "LightMode"="ForwardAdd" }
            Cull [_Cull]
            Blend [_SrcBlend] One
            ZWrite Off

            CGPROGRAM
            #pragma target 3.0
            #pragma vertex surface_vertex
            #pragma fragment light_pixel
            #pragma multi_compile_fwdadd_fullshadows
            #pragma multi_compile_fog
            #pragma multi_compile_instancing
            #pragma shader_feature_local _ _ALPHATEST_ON _ALPHABLEND_ON
            #include "Toon.cginc"
            ENDCG
        }

        Pass
        {
            Name "SHADOW"
            Tags { "LightMode"="ShadowCaster" }
            Cull [_Cull]

            CGPROGRAM
            #pragma target 3.0
            #pragma vertex shadow_vertex
            #pragma fragment shadow_pixel
            #pragma multi_compile_shadowcaster
            #pragma multi_compile_instancing
            #pragma shader_feature_local _ _ALPHATEST_ON _ALPHABLEND_ON
            #include "Toon.cginc"
            ENDCG
        }
    }
}
