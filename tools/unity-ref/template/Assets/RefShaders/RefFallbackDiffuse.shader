// Dev-only reference shader: Ref/Unlit with Fallback "Diffuse" (a built-in shader), for how Unity stores fallbacks and
// dependencies (RefCube.BuildAll).
Shader "Ref/RefFallbackDiffuse"
{
    Properties
    {
        _Color ("Color", Color) = (1, 0.5, 0, 1)
    }
    SubShader
    {
        Tags { "RenderType"="Opaque" }
        Pass
        {
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #include "UnityCG.cginc"

            fixed4 _Color;

            float4 vert(float4 vertex : POSITION) : SV_POSITION
            {
                return UnityObjectToClipPos(vertex);
            }

            fixed4 frag() : SV_Target
            {
                return _Color;
            }
            ENDCG
        }
    }
    Fallback "Diffuse"
}
