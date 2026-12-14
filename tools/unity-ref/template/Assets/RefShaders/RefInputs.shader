// Dev-only reference shader: reads every vertex input semantic and several parameter kinds
// (texture + sampler, float/int/array/matrix globals), so the bind-channel and parameter
// records Unity writes for them can be read back (see tools/unity-ref/README.md).
Shader "Ref/Inputs"
{
    Properties
    {
        _MainTex ("Texture", 2D) = "white" {}
        _Color ("Color", Color) = (1, 1, 1, 1)
        _Scale ("Scale", Float) = 1
        _Count ("Count", Int) = 2
    }
    SubShader
    {
        Tags { "RenderType"="Opaque" "Queue"="Geometry" }
        Pass
        {
            Tags { "LightMode"="ForwardBase" }
            Cull Back
            ZWrite On
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma target 3.0
            #include "UnityCG.cginc"

            sampler2D _MainTex;
            float4 _MainTex_ST;
            fixed4 _Color;
            float _Scale;
            int _Count;
            float4 _Array[4];
            float4x4 _Matrix;

            struct appdata
            {
                float4 vertex : POSITION;
                float3 normal : NORMAL;
                float4 tangent : TANGENT;
                float4 color : COLOR;
                float4 uv0 : TEXCOORD0;
                float4 uv1 : TEXCOORD1;
                float4 uv2 : TEXCOORD2;
                float4 uv3 : TEXCOORD3;
                float4 uv4 : TEXCOORD4;
                float4 uv5 : TEXCOORD5;
                float4 uv6 : TEXCOORD6;
                float4 uv7 : TEXCOORD7;
            };

            struct v2f
            {
                float4 pos : SV_POSITION;
                float2 uv : TEXCOORD0;
                float4 extra : TEXCOORD1;
            };

            v2f vert(appdata v)
            {
                v2f o;
                o.pos = UnityObjectToClipPos(v.vertex * _Scale);
                o.uv = TRANSFORM_TEX(v.uv0, _MainTex);
                o.extra = float4(v.normal, 0) + v.tangent + v.color + v.uv1 + v.uv2 + v.uv3 + v.uv4
                    + v.uv5 + v.uv6 + v.uv7 + mul(_Matrix, v.vertex);
                return o;
            }

            fixed4 frag(v2f i) : SV_Target
            {
                float4 c = tex2D(_MainTex, i.uv) * _Color;
                for (int k = 0; k < _Count; k++) c += _Array[k] * 0.01;
                return c + i.extra * 0.0001;
            }
            ENDCG
        }
    }
}
