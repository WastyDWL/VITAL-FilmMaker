// Own shader implementing the documented Vital surface equations in byte/gamma space.
// c0: day RGB, lightmap enabled; c1: unlit, alpha source, mask contrast, alpha exponent.
// c2: surface mode, multiply framebuffer, night intensity, reflection opacity.
// c3: emissive RGB, intensity; c4: UV offset and detail scale.
#ifndef SURFACE_MODE
#define SURFACE_MODE 0
#endif
sampler2D base_map : register(s0);
sampler2D light_map : register(s1);
sampler2D mask_map : register(s2);
sampler2D detail_map : register(s3);
sampler2D shadow_map : register(s4);
sampler2D water_bump : register(s5);
float4 daylight : register(c0);
float4 options : register(c1);
float4 effect : register(c2);
float4 emission : register(c3);
float4 uvfx : register(c4);
float4 fog_color : register(c5);
float4 limits : register(c6);
float4 water_color : register(c7);
float4 wave : register(c8);
float4 bump_params : register(c9); // bumpiness, specular intensity, light strength
float4 bump_dir : register(c10);
float4 eye_pos : register(c11);
float4 swell0 : register(c12);
float4 swell1 : register(c13);
float4 swell2 : register(c14);
float4 swell_drift : register(c15);
row_major float4x4 world_to_shadow : register(c16);
float4 shadow_options : register(c20);
float4 point_pos_radius[4] : register(c21);
float4 point_rgb[4] : register(c25);
float4 point_options : register(c29);
 // enabled, texel size, depth bias, native strength
float shadow_depth(float2 uv){float2 packed=tex2Dlod(shadow_map,float4(uv,0,0)).rg;return dot(packed,float2(65280,255))/65535;}
float visibility(float3 wp){
    float4 q=mul(float4(wp,1),world_to_shadow);float3 n=q.xyz/max(q.w,0.001);
    float2 uv=0.5+n.xy*float2(0.5,-0.5);
    if(uv.x<=0||uv.x>=1||uv.y<=0||uv.y>=1||n.z<0||n.z>1)return 1;
    float s=shadow_options.y*0.75;float z=n.z-shadow_options.z;
    // Like SHADOWIMAGE PSH 271: four mask taps, each contributes 0.125.
    float count=step(shadow_depth(uv+float2(-s,-s)),z)+step(shadow_depth(uv+float2(s,-s)),z)+step(shadow_depth(uv+float2(-s,s)),z)+step(shadow_depth(uv+float2(s,s)),z);
    return 1-count*0.125*shadow_options.w;
}

float4 shore(float2 uv,float4 p,float drift,float t){
    uv.y -= sqrt(abs(sin(t*6.2831853*p.x/3+p.z)))*p.y*2;
    uv.y += p.w+0.5; uv.x+=t*drift;
    return tex2D(base_map,uv)*step(0,uv.y)*step(uv.y,1);
}
 // fog start/end, reflection plane, clipping enabled
float4 main(float4 diffuse : COLOR0, float2 uv:TEXCOORD0, float2 lm:TEXCOORD1, float2 maskuv:TEXCOORD2, float4 envuv:TEXCOORD3, float2 height_depth:TEXCOORD4, float4 projected:TEXCOORD5, float3 wp:TEXCOORD6, float3 wn:TEXCOORD7) : COLOR0 {
    if(limits.w>0.5) clip(height_depth.x-limits.z);
    float4 b = tex2D(base_map,uv + uvfx.xy);
    float3 light = diffuse.rgb;
    if (daylight.w > 0.5) light += tex2D(light_map,lm).rgb * daylight.rgb;
    float3 surface = b.rgb;
    float alpha = 1.0;
    if (options.y > 0.5 && options.y < 1.5) alpha = b.a;
    if (options.y >= 1.5) {
        float m = options.y < 2.5 ? diffuse.a : tex2D(mask_map,maskuv).a;
        if (options.z > 0.5) m *= m;
        if (options.w > 0.5) m *= pow(b.a, options.w);
        alpha = m;
    }
    if (SURFACE_MODE > 0.5 && SURFACE_MODE < 2.5) {
        float3 env=tex2D(detail_map,envuv.xy).rgb;
        if(SURFACE_MODE < 1.5) surface += env*b.a;
        else {
            env *= effect.w;
            surface += env * (daylight.w > 0.5 ? effect.w : 1.0);
            alpha = b.a+dot(env,float3(0.3,0.6,0.1));
        }
    }
    if (SURFACE_MODE > 4.5 && SURFACE_MODE < 5.5) {
        float4 detail=tex2D(detail_map,uv*uvfx.zw);
        surface=lerp(surface,detail.rgb,detail.a);
    }
    if(SURFACE_MODE>5.5 && SURFACE_MODE<6.5) {
        // The ocean mesh contains overlapping coarse triangles with different baked light
        // records. Until native water lighting streams are fully mapped, use the sky
        // modulation as continuous lighting instead of creating visible triangle seams.
        light=max(daylight.rgb,effect.zzz*0.35);
        // SDK CreateWaterTexture V8U8 field, re-created exactly and uploaded as biased RG.
        // Native WATER SetCurrent rotates its TEXBEM matrix by 9 rad/s.
        float2 bump=clamp((tex2D(water_bump,uv).rg*255.0-128.0)/127.0,-1.0,1.0);
        float c=cos(wave.z*9.0),s=sin(wave.z*9.0);
        float2 shift=float2(c*bump.x-s*bump.y,s*bump.x+c*bump.y)*wave.x;
        float4 detail=tex2D(base_map,uv+shift+uvfx.xy);
        float fresnel=(1-projected.w)*(1-projected.w);
        if(wave.w>0.5){
            float2 screen=0.5+0.5*projected.xy/max(projected.z,0.001)*float2(1,-1);
            surface=tex2D(detail_map,saturate(screen+shift)).rgb*water_color.rgb+detail.rgb;
            alpha=saturate(detail.a+fresnel);
        }else{
            float4 env=tex2D(detail_map,saturate(envuv.zw+shift));
            surface=env.rgb;
            alpha=saturate(env.a+fresnel);
        }
    }
    // Native overbright is applied AFTER lighting, not before or in linear color space.
    float3 color=options.x>0.5 ? surface : saturate(surface*light*1.3);
    if(SURFACE_MODE>6.5 && SURFACE_MODE<7.5 && options.x<0.5) {
        // BUMPMAP_* diffuse and specular equations. Derive a tangent frame from
        // actual world coordinates and UV gradients, not an invented normal texture.
        float3 n=normalize(wn);
        float3 dx=ddx(wp),dy=ddy(wp);float2 tx=ddx(uv),ty=ddy(uv);
        float det=tx.x*ty.y-tx.y*ty.x;
        if(abs(det)>0.0000001){
            float3 tangent=normalize((dx*ty.y-dy*tx.y)/det);
            float3 bitangent=normalize((dy*tx.x-dx*ty.x)/det);
            tangent=normalize(tangent-n*dot(n,tangent));bitangent=normalize(bitangent-n*dot(n,bitangent));
            float3 bump=tex2D(detail_map,uv+uvfx.xy).rgb*2-1;
            float3 l=normalize(-bump_dir.xyz),v=normalize(eye_pos.xyz-wp);
            float3 lt=normalize(float3(dot(tangent,l),dot(bitangent,l),dot(n,l)));
            float3 vt=normalize(float3(dot(tangent,v),dot(bitangent,v),dot(n,v)));
            float diff=(0.1+0.7*saturate(dot(lt,bump)))*2;
            color=saturate(surface*light*1.3*lerp(1,diff,bump_params.x));
            float spec=pow(saturate(dot(reflect(-lt,bump),vt)),4)*bump_params.y*2*bump_params.z;
            color=saturate(color+spec*light);
        }
    }
    if(SURFACE_MODE>7.5 && SURFACE_MODE<8.5) {
        // All three original LANDSWELL layers refer to wave1 in the shipped MAT.
        float4 w0=shore(uv,swell0,swell_drift.x,wave.z);
        float4 w1=shore(uv,swell1,swell_drift.y,wave.z);
        float4 w2=shore(uv,swell2,swell_drift.z,wave.z);
        float a=saturate(w0.a+w1.a+w2.a);
        alpha=saturate(2*a*(daylight.w>0.5?pow(diffuse.a,5):pow(projected.w,4)));
        color=saturate(w0.rgb+w1.rgb+w2.rgb)*(daylight.w>0.5?tex2D(light_map,lm).rgb:diffuse.rgb);
    }
    if(SURFACE_MODE>2.5 && SURFACE_MODE<3.5) color=lerp(color,b.rgb,saturate(b.a*effect.z));
    if(SURFACE_MODE>3.5 && SURFACE_MODE<4.5) color=lerp(color,emission.rgb,saturate(b.a*emission.a));
    if(effect.y>0.5) { color=lerp(float3(1,1,1),color,saturate(alpha)); alpha=1; }
    [branch] if(shadow_options.x>0.5) color*=visibility(wp);
    // Native POINTLIGHT_PASS0 radial attenuation; additive material contribution, not baked light twice.
    [branch] if(point_options.x>0.5&&options.x<0.5){float3 added=0;[unroll] for(int i=0;i<4;i++){float3 delta=point_pos_radius[i].xyz-wp;float r=max(point_pos_radius[i].w,0.001);float k=saturate(1-dot(delta,delta)/(r*r));added+=point_rgb[i].xyz*k*saturate(dot(normalize(wn),normalize(delta)));}color=saturate(color+surface*added*1.3);}

    if(fog_color.w>0.5) { float fog=saturate((height_depth.y-limits.x)/max(limits.y-limits.x,0.001)); color=lerp(color,fog_color.rgb,fog); }
    return float4(saturate(color), saturate(alpha));
}
