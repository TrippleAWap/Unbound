// Dev-only reference surface shader: an Occlusion write (differs from RefSurface.shader only there), for
// Unity's generated code and built Shader object (RefCube.BuildAll).
Shader "Ref/RefSurfaceOcclusion"
{
    Properties
    {
        _Color ("Color", Color) = (1, 1, 1, 1)
        _MainTex ("Albedo", 2D) = "white" {}
        _OcclusionMap ("Occlusion", 2D) = "white" {}
    }
    SubShader
    {
        Tags { "RenderType"="Opaque" }
        LOD 200

        CGPROGRAM
        #pragma surface surf Standard fullforwardshadows
        #pragma target 3.0

        sampler2D _MainTex;
        fixed4 _Color;
        sampler2D _OcclusionMap;

        struct Input
        {
            float2 uv_MainTex;
        };

        void surf(Input IN, inout SurfaceOutputStandard o)
        {
            fixed4 c = tex2D(_MainTex, IN.uv_MainTex) * _Color;
            o.Albedo = c.rgb;
            o.Occlusion = tex2D(_OcclusionMap, IN.uv_MainTex).g;
            o.Alpha = c.a;
        }
        ENDCG
    }
}
