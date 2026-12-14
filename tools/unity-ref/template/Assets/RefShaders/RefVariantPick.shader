// Dev-only test shader: shows on sight which variant the player picked. Built with the
// material keyword _GREEN_ON it should render green and lit; red = the shader_feature variant
// was not found, magenta = a variant meant for a keyword nobody enables was picked.
Shader "Ref/VariantPick"
{
    Properties
    {
        _Color ("Tint", Color) = (1, 1, 1, 1)
    }
    SubShader
    {
        Tags { "RenderType"="Opaque" }
        Pass
        {
            Tags { "LightMode"="ForwardBase" }
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma multi_compile_fwdbase
            #pragma multi_compile _ _NEVER_ON
            #pragma shader_feature_local _GREEN_ON
            #pragma multi_compile_fog
            #pragma multi_compile_instancing
            #include "UnityCG.cginc"
            #include "AutoLight.cginc"
            float4 _Color;
            float4 _LightColor0;
            struct appdata { float4 vertex : POSITION; float3 normal : NORMAL; UNITY_VERTEX_INPUT_INSTANCE_ID };
            struct v2f
            {
                float4 pos : SV_POSITION;
                float3 normal : TEXCOORD0;
                SHADOW_COORDS(1)
                UNITY_FOG_COORDS(2)
                UNITY_VERTEX_OUTPUT_STEREO
            };
            v2f vert(appdata v)
            {
                v2f o;
                UNITY_SETUP_INSTANCE_ID(v);
                UNITY_INITIALIZE_VERTEX_OUTPUT_STEREO(o);
                o.pos = UnityObjectToClipPos(v.vertex);
                o.normal = UnityObjectToWorldNormal(v.normal);
                TRANSFER_SHADOW(o);
                UNITY_TRANSFER_FOG(o, o.pos);
                return o;
            }
            float4 frag(v2f i) : SV_Target
            {
                float3 base = float3(1, 0, 0);
                #ifdef _GREEN_ON
                base = float3(0, 1, 0);
                #endif
                #ifdef _NEVER_ON
                base = float3(1, 0, 1);
                #endif
                float3 n = normalize(i.normal);
                float ndl = saturate(dot(n, _WorldSpaceLightPos0.xyz));
                float3 light = _LightColor0.rgb * ndl * SHADOW_ATTENUATION(i) + ShadeSH9(float4(n, 1));
                float4 c = float4(base * _Color.rgb * (0.35 + 0.65 * saturate(light)), 1);
                UNITY_APPLY_FOG(i.fogCoord, c);
                return c;
            }
            ENDCG
        }
        Pass
        {
            Tags { "LightMode"="ShadowCaster" }
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma multi_compile_shadowcaster
            #include "UnityCG.cginc"
            struct v2f { V2F_SHADOW_CASTER; };
            v2f vert(appdata_base v)
            {
                v2f o;
                TRANSFER_SHADOW_CASTER_NORMALOFFSET(o)
                return o;
            }
            float4 frag(v2f i) : SV_Target { SHADOW_CASTER_FRAGMENT(i) }
            ENDCG
        }
    }
}
