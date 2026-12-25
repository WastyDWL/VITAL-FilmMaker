// Depth-aware near/far cinematic blur. This is a screen-space lens effect,
// not a claim of the original game's optical simulation or physically exact bokeh.
sampler2D scene_tex:register(s0);
sampler2D linear_depth:register(s1);
float4 lens:register(c0); // inverse output size, focal plane metres, strength
float4 aperture:register(c1); // pixel radius at full strength
static const float2 disk[12] = {
    float2(-0.326,-0.406),float2(-0.840,-0.074),float2(-0.696,0.457),
    float2(-0.203,0.621),float2(0.962,-0.195),float2(0.473,-0.480),
    float2(0.519,0.767),float2(0.185,-0.893),float2(0.507,0.064),
    float2(0.896,0.412),float2(-0.322,-0.933),float2(-0.790,-0.602)
};
float depth_m(float2 uv) { return dot(tex2Dlod(linear_depth,float4(uv,0,0)).rgb,float3(16711680.0,65280.0,255.0))*(50000.0/16777215.0); }
float defocus(float d) { return (d-lens.z)/max(d,0.1); }
float4 main(float2 uv:TEXCOORD0):COLOR0 {
    float3 center = tex2D(scene_tex,uv).rgb;
    float z = depth_m(uv);
    float delta = defocus(z);
    float radius = saturate((abs(delta)-0.02)*1.25)*aperture.x*lens.w;
    if(radius < 0.35) return float4(center,1);
    // Reject samples across disjoint visible depths or focus sides; avoids
    // bleeding a blurred background over an in-focus actor silhouette.
    float4 sum = float4(center,1);
    [unroll] for(int i=0;i<12;i++) {
        float2 at = uv + disk[i]*radius*lens.xy;
        float sample_z = depth_m(at);
        float wd = saturate(1.0-abs(sample_z-z)/max(0.35,z*0.35));
        float sample_delta = defocus(sample_z);
        float same_side = step(0,delta*sample_delta);
        float sample_blur = saturate(abs(sample_delta)*4.0);
        float w = wd*same_side*sample_blur;
        sum += float4(tex2D(scene_tex,at).rgb*w,w);
    }
    return float4(sum.rgb/max(sum.a,0.001),1);
}
