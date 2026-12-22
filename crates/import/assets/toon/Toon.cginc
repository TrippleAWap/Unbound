// Cartoon shading for models made with MToon or for MikuMikuDance.
#include "UnityCG.cginc"
#include "Lighting.cginc"
#include "AutoLight.cginc"

sampler2D _MainTex, _ShadeTexture, _BumpMap, _EmissionMap, _SphereMap, _OutlineWidthTexture;
float4 _MainTex_ST;
half4 _Color, _ShadeColor, _EmissionColor, _RimColor, _OutlineColor;
half _Cutoff, _BumpScale, _ShadeEdge, _LitEdge, _RimPower, _SphereMultiplies, _OutlineWidth;

half opacity(half alpha)
{
#if defined(_ALPHATEST_ON)
    clip(alpha - _Cutoff);
#endif
#if defined(_ALPHABLEND_ON)
    return alpha;
#else
    return 1;
#endif
}

struct Vertex
{
    float4 vertex : POSITION;
    float3 normal : NORMAL;
    float4 tangent : TANGENT;
    float2 uv : TEXCOORD0;
    UNITY_VERTEX_INPUT_INSTANCE_ID
};

struct Surface
{
    float4 pos : SV_POSITION;
    float2 uv : TEXCOORD0;
    float3 world : TEXCOORD1;
    half3 normal : TEXCOORD2;
    half4 tangent : TEXCOORD3;
    UNITY_FOG_COORDS(4)
    UNITY_SHADOW_COORDS(5)
    UNITY_VERTEX_OUTPUT_STEREO
};

Surface surface_vertex(Vertex v)
{
    Surface o;
    UNITY_SETUP_INSTANCE_ID(v);
    UNITY_INITIALIZE_OUTPUT(Surface, o);
    UNITY_INITIALIZE_VERTEX_OUTPUT_STEREO(o);
    o.pos = UnityObjectToClipPos(v.vertex);
    o.uv = TRANSFORM_TEX(v.uv, _MainTex);
    o.world = mul(unity_ObjectToWorld, v.vertex).xyz;
    o.normal = UnityObjectToWorldNormal(v.normal);
    half side = v.tangent.w * unity_WorldTransformParams.w;
    o.tangent = half4(UnityObjectToWorldDir(v.tangent.xyz), side);
    UNITY_TRANSFER_FOG(o, o.pos);
    UNITY_TRANSFER_SHADOW(o, v.uv);
    return o;
}

half3 bumped_normal(Surface i, bool is_front)
{
    half3 bump = UnpackScaleNormal(tex2D(_BumpMap, i.uv), _BumpScale);
    half3 bitangent = cross(i.normal, i.tangent.xyz) * i.tangent.w;
    half3 n = normalize(i.tangent.xyz * bump.x + bitangent * bump.y + i.normal * bump.z);
    return is_front ? n : -n;
}

half3 toon(half3 lit_color, half2 uv, half facing)
{
    half3 shade = _ShadeColor.rgb * tex2D(_ShadeTexture, uv).rgb * lit_color;
    half lit = saturate((facing - _ShadeEdge) / max(_LitEdge - _ShadeEdge, 1e-4));
    return lerp(shade, lit_color, lit);
}

/// Where most of the light comes from: the sun, or else the light probes' brightest side.
half3 main_light_direction()
{
    half3 probes = unity_SHAr.xyz + unity_SHAg.xyz + unity_SHAb.xyz;
    return normalize(_WorldSpaceLightPos0.xyz + probes * 1e-2 + half3(0, 1e-3, 1e-3));
}

half4 base_pixel(Surface i, bool is_front : SV_IsFrontFace) : SV_Target
{
    UNITY_SETUP_STEREO_EYE_INDEX_POST_VERTEX(i);
    half4 texel = tex2D(_MainTex, i.uv) * _Color;
    half alpha = opacity(texel.a);
    half3 n = bumped_normal(i, is_front);
    half3 view = normalize(UnityWorldSpaceViewDir(i.world));

    UNITY_LIGHT_ATTENUATION(reaches, i, i.world);
    half facing = dot(n, main_light_direction());
    half3 color = toon(texel.rgb, i.uv, min(facing, reaches * 2 - 1));
    half3 ambient = max(ShadeSH9(half4(0, 0, 0, 1)), 0);
    half3 light = min(_LightColor0.rgb + ambient, 1);

    half3 side = normalize(cross(view, half3(0, 1, 0)));
    half2 on_sphere = half2(-dot(side, n), dot(cross(side, view), n)) * 0.495 + 0.5;
    half3 sphere = tex2D(_SphereMap, on_sphere).rgb;
    color = _SphereMultiplies > 0.5 ? color * sphere : color + sphere;
    color += _RimColor.rgb * pow(saturate(1 - dot(n, view)), max(_RimPower, 1e-3));
    color = color * light + tex2D(_EmissionMap, i.uv).rgb * _EmissionColor.rgb;
    UNITY_APPLY_FOG(i.fogCoord, color);
    return half4(color, alpha);
}

half4 light_pixel(Surface i, bool is_front : SV_IsFrontFace) : SV_Target
{
    UNITY_SETUP_STEREO_EYE_INDEX_POST_VERTEX(i);
    half4 texel = tex2D(_MainTex, i.uv) * _Color;
    half alpha = opacity(texel.a);
    half3 n = bumped_normal(i, is_front);
    UNITY_LIGHT_ATTENUATION(reaches, i, i.world);
    half facing = dot(n, normalize(UnityWorldSpaceLightDir(i.world)));
    half3 color = toon(texel.rgb, i.uv, facing) * min(_LightColor0.rgb, 1) * reaches;
    // Lights behind the surface don't reach it.
    color *= saturate(facing + 1);
    UNITY_APPLY_FOG_COLOR(i.fogCoord, color, half4(0, 0, 0, 0));
    return half4(color, alpha);
}

struct Shadow
{
    V2F_SHADOW_CASTER;
    float2 uv : TEXCOORD1;
    UNITY_VERTEX_OUTPUT_STEREO
};

Shadow shadow_vertex(appdata_base v)
{
    Shadow o;
    UNITY_SETUP_INSTANCE_ID(v);
    UNITY_INITIALIZE_VERTEX_OUTPUT_STEREO(o);
    TRANSFER_SHADOW_CASTER_NORMALOFFSET(o)
    o.uv = TRANSFORM_TEX(v.texcoord, _MainTex);
    return o;
}

half4 shadow_pixel(Shadow i) : SV_Target
{
#if defined(_ALPHATEST_ON) || defined(_ALPHABLEND_ON)
    clip(tex2D(_MainTex, i.uv).a * _Color.a - _Cutoff);
#endif
    SHADOW_CASTER_FRAGMENT(i)
}

struct Outline
{
    float4 pos : SV_POSITION;
    float2 uv : TEXCOORD0;
    UNITY_FOG_COORDS(1)
    UNITY_VERTEX_OUTPUT_STEREO
};

Outline outline_vertex(Vertex v)
{
    Outline o;
    UNITY_SETUP_INSTANCE_ID(v);
    UNITY_INITIALIZE_OUTPUT(Outline, o);
    UNITY_INITIALIZE_VERTEX_OUTPUT_STEREO(o);
    o.uv = TRANSFORM_TEX(v.uv, _MainTex);
    half width = _OutlineWidth * tex2Dlod(_OutlineWidthTexture, float4(o.uv, 0, 0)).g;
    float3 world = mul(unity_ObjectToWorld, v.vertex).xyz;
    world += UnityObjectToWorldNormal(v.normal) * width;
    o.pos = UnityWorldToClipPos(world);
    UNITY_TRANSFER_FOG(o, o.pos);
    return o;
}

half4 outline_pixel(Outline i) : SV_Target
{
    UNITY_SETUP_STEREO_EYE_INDEX_POST_VERTEX(i);
    half4 texel = tex2D(_MainTex, i.uv) * _Color;
    half alpha = opacity(texel.a);
    half3 light = min(_LightColor0.rgb + max(ShadeSH9(half4(0, 0, 0, 1)), 0), 1);
    half3 color = _OutlineColor.rgb * light;
    UNITY_APPLY_FOG(i.fogCoord, color);
    return half4(color, alpha);
}