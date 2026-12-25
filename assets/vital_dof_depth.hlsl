// Cinematic extension: encode actual eye-space Z (metres), not non-linear Z-buffer.
// RGB24 in a normal render-target texture; point sampling preserves the bytes.
sampler2D base_map : register(s0);
sampler2D mask_map : register(s1);
float4 settings : register(c0); // alpha-test flag, native alpha source, highcontrast, exponent
float4 uvfx : register(c1);
float4 main(float4 diffuse:COLOR0, float2 uv:TEXCOORD0, float2 maskuv:TEXCOORD2, float2 height_depth:TEXCOORD4):COLOR0 {
    if(settings.x > 0.5) {
        float a = 1.0;
        float tex_alpha = tex2D(base_map,uv+uvfx.xy).a;
        if(settings.y > 0.5 && settings.y < 1.5) a = tex_alpha;
        if(settings.y >= 1.5) {
            a = settings.y < 2.5 ? diffuse.a : tex2D(mask_map,maskuv).a;
            if(settings.z > 0.5) a *= a;
            if(settings.w > 0.5) a *= pow(saturate(tex_alpha),settings.w);
        }
        clip(a-128.0/255.0);
    }
    float packed = min(floor(saturate(height_depth.y/50000.0)*16777215.0+0.5),16777215.0);
    float hi = floor(packed/65536.0);
    float mid = floor((packed-hi*65536.0)/256.0);
    float lo = packed-hi*65536.0-mid*256.0;
    return float4(float3(hi,mid,lo)/255.0,1.0);
}
