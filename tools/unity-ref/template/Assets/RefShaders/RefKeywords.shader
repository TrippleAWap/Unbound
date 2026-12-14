// Dev-only reference shader: keyword pragmas (multi_compile / shader_feature, _local and
// per-stage forms) and Unity's built-in shorthand sets (fwdbase, fwdadd_fullshadows,
// shadowcaster, fog, instancing), so variant enumeration, keyword indices and order can be
// read back. Build with -Keywords '_FEAT_ON LOCF' (see tools/unity-ref/README.md).
Shader "Ref/Keywords"
{
    Properties
    {
        _Color ("Color", Color) = (1, 1, 1, 1)
    }
    SubShader
    {
        Tags { "RenderType"="Opaque" }
        Pass
        {
            Name "Custom"
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma multi_compile _ KW_A KW_B
            #pragma multi_compile __ KW_C
            #pragma shader_feature _FEAT_ON
            #pragma shader_feature _ _FEAT_OFF
            #pragma multi_compile_local _ LOC_A
            #pragma shader_feature_local_fragment _ LOCF
            #pragma multi_compile_vertex _ VTX_ONLY
            #include "UnityCG.cginc"
            float4 _Color;
            struct v2f { float4 pos : SV_POSITION; float4 c : TEXCOORD0; };
            v2f vert(float4 v : POSITION)
            {
                v2f o;
                o.pos = UnityObjectToClipPos(v);
                o.c = 0;
                #ifdef VTX_ONLY
                o.c.x += 0.5;
                #endif
                #ifdef LOC_A
                o.c.y += 0.25;
                #endif
                return o;
            }
            float4 frag(v2f i) : SV_Target
            {
                float4 c = _Color + i.c;
                #if defined(KW_A)
                c.r *= 0.5;
                #elif defined(KW_B)
                c.g *= 0.5;
                #endif
                #ifdef KW_C
                c.b *= 0.5;
                #endif
                #ifdef _FEAT_ON
                c.a *= 0.75;
                #endif
                #ifdef _FEAT_OFF
                c.a *= 0.25;
                #endif
                #ifdef LOCF
                c.rgb *= 0.9;
                #endif
                return c;
            }
            ENDCG
        }
        Pass
        {
            Name "FogInstancing"
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma multi_compile_fog
            #pragma multi_compile_instancing
            #include "UnityCG.cginc"
            struct appdata { float4 vertex : POSITION; UNITY_VERTEX_INPUT_INSTANCE_ID };
            struct v2f { float4 pos : SV_POSITION; UNITY_FOG_COORDS(0) UNITY_VERTEX_OUTPUT_STEREO };
            v2f vert(appdata v)
            {
                v2f o;
                UNITY_SETUP_INSTANCE_ID(v);
                UNITY_INITIALIZE_VERTEX_OUTPUT_STEREO(o);
                o.pos = UnityObjectToClipPos(v.vertex);
                UNITY_TRANSFER_FOG(o, o.pos);
                return o;
            }
            float4 frag(v2f i) : SV_Target
            {
                float4 c = 1;
                UNITY_APPLY_FOG(i.fogCoord, c);
                return c;
            }
            ENDCG
        }
        Pass
        {
            Tags { "LightMode"="ForwardBase" }
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma multi_compile_fwdbase
            #include "UnityCG.cginc"
            #include "AutoLight.cginc"
            struct v2f { float4 pos : SV_POSITION; SHADOW_COORDS(0) };
            v2f vert(appdata_base v)
            {
                v2f o;
                o.pos = UnityObjectToClipPos(v.vertex);
                TRANSFER_SHADOW(o);
                return o;
            }
            float4 frag(v2f i) : SV_Target { return SHADOW_ATTENUATION(i); }
            ENDCG
        }
        Pass
        {
            Tags { "LightMode"="ForwardAdd" }
            Blend One One
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #pragma multi_compile_fwdadd_fullshadows
            #include "UnityCG.cginc"
            #include "AutoLight.cginc"
            struct v2f { float4 pos : SV_POSITION; float3 worldPos : TEXCOORD0; SHADOW_COORDS(1) };
            v2f vert(appdata_base v)
            {
                v2f o;
                o.pos = UnityObjectToClipPos(v.vertex);
                o.worldPos = mul(unity_ObjectToWorld, v.vertex).xyz;
                TRANSFER_SHADOW(o);
                return o;
            }
            float4 frag(v2f i) : SV_Target
            {
                UNITY_LIGHT_ATTENUATION(atten, i, i.worldPos);
                return atten;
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
