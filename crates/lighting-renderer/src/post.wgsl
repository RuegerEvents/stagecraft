struct Camera {
    projection: mat4x4f,
    eye_floor: vec4f,
    forward_mode: vec4f,
    atmosphere: vec4f,
    effect: vec4f,
    mirror:vec4f,
    room:vec4f,
}
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var lattice: texture_3d<f32>;
@group(0) @binding(2) var repeat_filter: sampler;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var glow: texture_2d<f32>;
@group(1) @binding(2) var linear_filter: sampler;

@group(1) @binding(3) var flare_image:texture_2d<f32>;

struct Screen {
    @builtin(position) clip: vec4f,
    @location(0) uv: vec2f,
}
@vertex fn fullscreen(@builtin(vertex_index) i:u32) -> Screen {
    let uv = vec2f(f32((i<<1u)&2u),f32(i&2u));
    return Screen(vec4f(uv*vec2f(2,-2)+vec2f(-1,1),0,1),uv);
}

fn blur(uv:vec2f)->vec3f {
    let d = vec2f(0.94)/vec2f(textureDimensions(image));
    let s = vec2f(d.x,-d.y);
    return 0.25*(textureSampleLevel(image,linear_filter,uv+d,0.).rgb+
                 textureSampleLevel(image,linear_filter,uv-d,0.).rgb+
                 textureSampleLevel(image,linear_filter,uv+s,0.).rgb+
                 textureSampleLevel(image,linear_filter,uv-s,0.).rgb);
}

@fragment fn extract(s:Screen)->@location(0) vec4f {
    let c = blur(s.uv);
    return vec4f(max(c-0.42,vec3f(0)),1.);
}
@fragment fn shrink(s:Screen)->@location(0) vec4f {
    return vec4f(blur(s.uv),1.);
}
@fragment fn expand(s:Screen)->@location(0) vec4f {
    let d = 0.9/vec2f(textureDimensions(image));
    var total=vec3f(0.);
    for(var i=0u;i<8u;i++){
        let angle=f32(i)*0.78539816;
        total+=textureSampleLevel(image,linear_filter,s.uv+d*vec2f(cos(angle),sin(angle)),0.).rgb;
    }
    return vec4f(total*0.115,1.);
}

// Six-point diffraction from a three-axis aperture. Use only visible
// HDR highlights, before bloom expansion, so broad washes do not streak.
@fragment fn streaks(s:Screen)->@location(0) vec4f{
    let size=vec2f(textureDimensions(image));
    let aspect=vec2f(size.y/size.x,1.);
    let axes=array<vec2f,3>(vec2f(0.93969,0.34202),vec2f(0.17365,0.98481),vec2f(-0.76604,0.64279));
    var total=vec3f(0.);
    for(var i=0u;i<3u;i++){
        for(var j=1u;j<=14u;j++){
            let t=f32(j)/14.;
            let shift=axes[i]*aspect*(0.092*t*(0.44+0.56*t));
            let a=textureSampleLevel(image,linear_filter,s.uv+shift,0.).rgb;
            let b=textureSampleLevel(image,linear_filter,s.uv-shift,0.).rgb;
            let falloff=(1.-t)*(1.-t);
            total+=(max(a-0.85,vec3f(0.))+max(b-0.85,vec3f(0.)))*falloff;
        }
    }
    return vec4f(total*0.042,1.);
}

@fragment fn display(s:Screen)->@location(0) vec4f {
    var c = textureSampleLevel(image,linear_filter,s.uv,0.).rgb;
    if any(textureDimensions(glow)!=textureDimensions(image)) {
        let halo = textureSampleLevel(glow,linear_filter,s.uv,0.).rgb;
        c += halo*camera.effect.x*(0.041+0.12*camera.effect.x);
    }
    if any(textureDimensions(flare_image)!=textureDimensions(image)) {
        c+=camera.room.z*textureSampleLevel(flare_image,linear_filter,s.uv,0.).rgb;
    }
    // Low-frequency veil from ambient light scattered outside the beams.
    // Reconstruct the camera ray so the pattern stays in the room on orbit.
    let air=camera.atmosphere;
    if camera.forward_mode.w>0. && air.x>0. {
        let proj=transpose(camera.projection);
        let ndc=s.uv*vec2f(2.,-2.)+vec2f(-1.,1.);
        let ray=camera.forward_mode.xyz+proj[0].xyz*ndc.x/dot(proj[0].xyz,proj[0].xyz)
                                       +proj[1].xyz*ndc.y/dot(proj[1].xyz,proj[1].xyz);
        let drift=air.w*vec3f(-0.15,0.07,-0.05);
        let p=(camera.eye_floor.xyz+ray*2800.)*0.0007;
        let coarse=textureSampleLevel(lattice,repeat_filter,(p+drift)/64.,0.).x;
        let fine=textureSampleLevel(lattice,repeat_filter,(p*2.7+drift*2.+air.z*coarse)/64.,0.).x;
        let veil=air.x*(1.+air.y*(coarse+fine-1.));
        c=c*exp(-veil*0.17)+vec3f(0.007,0.010,0.017)*veil;
    }
    // Compress very bright apertures smoothly before display conversion.
    let mapped = c*(2.51*c+0.03)/(c*(2.43*c+0.59)+0.14);
    return vec4f(pow(clamp(mapped,vec3f(0),vec3f(1)),vec3f(1./2.2)),1.);
}
