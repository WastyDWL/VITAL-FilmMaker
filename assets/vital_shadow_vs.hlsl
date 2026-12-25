row_major float4x4 world_mat:register(c0);
row_major float4x4 shadow_view_projection:register(c4);
struct Out {float4 position:POSITION;float2 uv:TEXCOORD0;float depth:TEXCOORD1;};
Out main(float3 p:POSITION0,float2 uv:TEXCOORD0){Out o;o.position=mul(mul(float4(p,1),world_mat),shadow_view_projection);o.uv=uv;o.depth=o.position.z/o.position.w;return o;}
