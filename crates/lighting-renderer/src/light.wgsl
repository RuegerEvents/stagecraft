struct Bounce { point_radius:vec4f, normal:vec4f, energy:vec4f }
struct Camera {
    projection: mat4x4f,
    eye_floor: vec4f,
    forward_mode: vec4f,
    atmosphere: vec4f, // haze, wisp contrast, turbulence, accumulated time
    effect: vec4f, // glare, project, reflectivity, roughness
    mirror: vec4f, // deck elevation, reflection pass
    room: vec4f, // ambient, fill, flare, active bounce count
    bounces:array<Bounce,12>,
    projectors:array<mat4x4f,4>,
    plumes:array<mat4x4f,8>,
    counts:vec4f, // projector count, fog source count, offline flag, sampling phase
    drift:vec4f,
    footprint:vec4f,
}
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var lattice: texture_3d<f32>;
@group(0) @binding(2) var linear_filter: sampler;
@group(0) @binding(3) var masks: texture_2d_array<f32>;
@group(0) @binding(4) var shadows: texture_depth_2d_array;
@group(0) @binding(6) var deck_mask: texture_2d<f32>;
@group(0) @binding(5) var compare: sampler_comparison;
@group(1) @binding(1) var secondary: texture_2d<f32>;
@group(1) @binding(0) var depth: texture_depth_multisampled_2d;

@group(1) @binding(2) var receiver: texture_multisampled_2d<f32>;
@group(1) @binding(4) var normals: texture_multisampled_2d<f32>;
@group(1) @binding(3) var pictures: texture_2d_array<f32>;

const white = vec3f(0.91,0.96,1.);
// The permanent deck mask is independent of the detail shadow pool.
// Test the actual light segment, not a vertical projection of the receiver.
fn blocked(origin:vec3f, delta:vec3f)->bool {
    let dz=camera.mirror.x-origin.z;
    if camera.footprint.z<=0. || abs(dz)<1. || abs(delta.z-dz)<1. ||
        (dz>0.)!=(delta.z>dz) {return false;}
    let uv=(origin.xy+delta.xy*(dz/delta.z)-camera.footprint.xy)*camera.footprint.zw;
    if any(uv<vec2f(0.)) || any(uv>=vec2f(1.)) { return false; }
    return textureLoad(deck_mask,vec2i(uv*vec2f(textureDimensions(deck_mask))),0).r>0.5;
}

fn noise(p:vec3f) -> f32 {
    return textureSampleLevel(lattice,linear_filter,p/64.,0.).x;
}

// Advection along each nozzle velocity. The two history vectors store
// eight successive output samples, allowing a burst to drift after shutoff.
fn plume_density(point:vec3f)->f32{
    var total=0.;
    for(var i=0u;i<u32(camera.counts.y);i++){
        let source=camera.plumes[i];
        let q=(point-source[0].xyz)*0.001;
        let v=source[1].xyz;
        let age=dot(q,v)/max(dot(v,v),0.01);
        if age< -0.3 || age>=6. {continue;}
        let offset=q-v*max(age,0.);
        let width=source[0].w+max(age,0.)*source[1].w;
        let d2=dot(offset,offset)/(width*width);
        if d2>5. {continue;}
        let f=clamp((age-camera.drift.w)/0.8+1.,0.,6.999);
        let k=u32(f);
        let level=mix(source[2u+k/4u][k%4u],source[2u+(k+1u)/4u][(k+1u)%4u],fract(f));
        total+=level*exp(-1.35*d2-0.32*max(age,0.))*(1.-smoothstep(4.5,6.,age))*smoothstep(-0.3,0.,age);
    }
    return total;
}

// Density is anchored in world space. Two scales of flow distort a slowly
// advecting cloud, independent of both fixture motion and camera position.
fn density(point:vec3f) -> f32 {
    let a = camera.atmosphere;
    let amount=a.x+plume_density(point);
    if a.y==0. {return amount;}
    let p = (point-camera.drift.xyz)*vec3f(0.0012,0.0009,0.0018) + a.w*vec3f(-0.74,0.19,-0.23);
    let drift = vec3f(0.,0.,a.w*0.39);
    let flow = vec3f(noise(p*0.7+drift),noise(p.yzx+3.-drift),noise(p.zxy*0.8-drift));
    let q = p + a.z * (flow-0.5)*3.2;
    let fold = noise(q*1.6-drift);
    let warped = q+vec3f(0.5,0.8,1.)*a.z*(fold-0.5);
    let field = 0.48*noise(warped) + 0.29*noise(warped*2.65+drift) + 0.16*noise(warped*6.7-drift)+0.07*noise(warped*13.);
    let cloud = smoothstep(0.32,0.70,field);
    return amount*mix(1.,0.035+3.1*cloud*cloud,a.y);
}

struct Surface {
    @builtin(position) clip: vec4f,
    @location(0) point: vec3f,
    @location(1) normal: vec3f,
    @location(2) @interpolate(flat) selected: f32,
    @location(3) @interpolate(flat) paint:vec4f,
    @location(4) @interpolate(flat) finish:vec3f,
    @location(5) uv:vec2f,
}

@vertex fn mesh(@builtin(instance_index) index: u32, @location(0) pos: vec3f, @location(1) normal: vec3f,
                @location(2) x: vec4f, @location(3) y: vec4f,
                @location(4) z: vec4f, @location(5) t: vec4f,
                @location(6) paint:vec4f,@location(7) finish:vec3f,@location(8) uv:vec2f,
                @location(9) replacement:vec4f, @location(10) options:vec4f) -> Surface {
    let pose = mat4x4f(x,y,z,t);
    let point = pose * vec4f(pos,1);
    let selected = f32(index) >= camera.mirror.z && f32(index) < camera.mirror.w;
    let nm=mat3x3f(cross(y.xyz,z.xyz),cross(z.xyz,x.xyz),cross(x.xyz,y.xyz));
    let albedo=select(paint,replacement,replacement>=vec4f(0.));
    let physical=vec3f(select(finish.x,options.x,options.x>=0.),finish.y,select(finish.z,-1.,options.y>0.));
    return Surface(camera.projection * point, point.xyz, nm*normal, select(0.,1.,selected),albedo,physical,uv);
}

fn grid_line(xy:vec2f)->f32{
    let uv=xy/500.;
    let d=abs(fract(uv+0.5)-0.5)/max(fwidth(uv),vec2f(0.00001));
    return 1.-smoothstep(0.,1.1,min(d.x,d.y));
}

struct Finish {
    @location(0) radiance:vec4f,
    @location(1) reflectance:vec4f,
    @location(2) normal:vec4f,
}

// Map zero to an exact UNORM8 code so axis-aligned walls stay axis-aligned.
fn encode_normal(n:vec3f)->vec4f {
    return vec4f((n*127.+128.)/255.,1.);
}

fn shade(s:Surface)->Finish{
    let eye=normalize(camera.eye_floor.xyz-s.point);
    let uv_dx=dpdx(s.uv);
    let uv_dy=dpdy(s.uv);
    let line=grid_line(s.point.xy);
    var n=s.normal*inverseSqrt(max(1.e-12,dot(s.normal,s.normal)));
    // Derivatives here operate on a single primitive, before the depth resolve.
    // Supply a face normal for imported vertices with missing normals.
    let face=cross(dpdx(s.point),dpdy(s.point));
    let geometric=face*inverseSqrt(max(1.e-12,dot(face,face)));
    if dot(n,n)<0.5 { n=geometric; }
    n=select(-n,n,dot(n,eye)>0.);
    let grain=s.finish.y;
    let metal=s.finish.x;
    let rough=clamp(s.paint.w,0.08,1.);
    var base=s.paint.xyz;
    if s.finish.z>=0. {
        if grain==6. {
            let video=textureSampleLevel(pictures,linear_filter,s.uv,i32(s.finish.z),0.);
            let emitted=video.rgb*base*video.a*max(0.,sign(dot(s.normal,eye)));
            return Finish(vec4f(emitted,1.),vec4f(0.02,0.02,0.02,0.85),encode_normal(n));
        }
        let sample_color=textureSampleGrad(pictures,linear_filter,s.uv,i32(s.finish.z),uv_dx,uv_dy);
        if sample_color.a<0.45 {discard;}
        base*=sample_color.rgb;
    } else if grain>0. {
        // Millimetre-scale surface variation remains anchored in world space.
        let p=s.point;
        let fine=noise(p*0.14);
        if grain==1. {
            let joints=abs(fract(p.xy/vec2f(2000.,1000.))-0.5);
            let edge=smoothstep(0.496,0.5,max(joints.x,joints.y));
            base*=0.86+fine*0.17+noise(p*0.006)*0.1-edge*0.22;
        }else if grain==2. {
            base*=0.92+noise(p*0.004)*0.10+fine*0.06;
        }else if grain==3. {
            // The nap runs down. Following the normal instead would swirl it on round cloth.
            base*=0.80+0.22*noise(p*vec3f(0.05,0.05,0.001))+0.12*fine;
        }else if grain==5. {
            base*=0.80+0.36*noise(p*vec3f(0.002,0.09,0.04));
        }
    }
    let key=normalize(vec3f(-0.45,-0.65,0.78));
    let diffuse=max(dot(n,key),0.);
    let rim=pow(1.-clamp(dot(n,eye),0.,1.),3.);
    // Rooms are lit by their walls: only a hint of sky, or white cloth turns blue.
    let sky=vec3f(0.65,0.665,0.70)*(0.26+0.23*n.z);
    let spec=pow(max(0.,dot(n,normalize(key+eye))),mix(145.,5.,rough*rough));
    let edge=max(dot(n,normalize(vec3f(0.5,0.8,0.25))),0.);
    let sheen=select(0.03,0.14,grain==3.);
    let highlight=(spec+0.24*rim+0.5*pow(edge,4.))*(1.0-0.83*rough);
    let room=camera.room.x;
    let gain=room*(0.39+room*0.76);
    var ambient=gain*(base*(sky+vec3f(1.,0.87,0.72)*diffuse*0.70)*(1.-metal*0.52)
        +mix(vec3f(0.21),base*2.1,metal)*highlight+rim*sheen);
    // Approximate the illuminated patches as diffuse disks. Both faces
    // must see the connecting segment, and nearby energy is bounded.
    var indirect=vec3f(0.);
    for(var i=0u;i<u32(camera.room.w);i++){
        let b=camera.bounces[i];
        let to_patch=(b.point_radius.xyz-s.point)*0.001;
        let d2=dot(to_patch,to_patch);
        let radius=b.point_radius.w*0.001;
        let incoming=max(0.,dot(n,to_patch));
        let outgoing=max(0.,dot(b.normal.xyz,-to_patch));
        let falloff=incoming*outgoing/(max(0.001,d2)*(d2+radius*radius+0.12));
        indirect+=b.energy.xyz*falloff;
    }
    ambient+=camera.room.y*1.65*indirect*base*(1.-metal*0.8);
    for(var i=0u;i<u32(camera.counts.x);i++){
        let proj=camera.projectors[i];
        let delta=s.point-proj[0].xyz;
        let z=dot(delta,proj[3].xyz);
        if z>10. && !blocked(proj[0].xyz,delta) {
            let uv=0.5+vec2f(dot(delta,proj[1].xyz),-dot(delta,proj[2].xyz))/z;
            if all(uv>=vec2f(0.)) && all(uv<=vec2f(1.)){
                let tex=textureSampleLevel(pictures,linear_filter,clamp(uv,vec2f(0.001),vec2f(0.999)),i32(proj[0].w),0.);
                let incidence=max(0.,dot(n,-normalize(delta)));
                var visible=1.;
                if proj[2].w>=0. {
                    let scale=min(length(proj[1].xyz),length(proj[2].xyz));
                    let shadow_uv=0.5+vec2f(dot(delta,normalize(proj[1].xyz)),-dot(delta,normalize(proj[2].xyz)))*scale/z;
                    visible=textureSampleCompareLevel(shadows,compare,shadow_uv,i32(proj[2].w),10./max(10.,z-4.)+0.00002);
                }
                ambient+=base*tex.rgb*tex.a*incidence*proj[3].w*visible*min(4.,proj[1].w*proj[1].w/(z*z));
            }
        }
    }
    let on_deck=abs(s.point.z-camera.mirror.x)<1. && abs(n.z)>0.98;
    if camera.forward_mode.w==0. && on_deck && camera.eye_floor.z>camera.mirror.x {
        ambient+=vec3f(0.018*line);
    }
    if s.selected>0. {
        ambient=ambient*vec3f(1.3,0.84,0.38)+vec3f(1.,0.48,0.09)*(0.055+diffuse*0.17+rim*0.72);
    }
    return Finish(vec4f(ambient,1.),vec4f(base,rough),encode_normal(n));
}

@fragment fn solid(s:Surface)->Finish{return shade(s);}
@fragment fn mirror_solid(s:Surface)->@location(0) vec4f{
    let result=shade(s);
    if s.point.z<=camera.mirror.x+1. {discard;}
    return result.radiance;
}

fn quad(i:u32) -> vec2f {
    return array<vec2f,6>(vec2f(0,0),vec2f(1,0),vec2f(1,1),vec2f(0,0),vec2f(1,1),vec2f(0,1))[i];
}

@vertex fn floor_vertex(@builtin(vertex_index) i:u32) -> Surface {
    let p = vec3f((quad(i)-0.5)*150000.,camera.eye_floor.w);
    return Surface(camera.projection*vec4f(p,1),p,vec3f(0,0,1),0.,vec4f(0.),vec3f(0.),vec2f(0.));
}

@fragment fn grid(s:Surface) -> Finish {
    let line = grid_line(s.point.xy);
    let fade = exp(-length(s.point.xy)/8000.);
    let focus = camera.forward_mode.w==0.;
    let haze = select(camera.atmosphere.x,0.,focus);
    let grid = select(0.004,0.031,focus)*line;
    let fog = (1.-exp(-distance(s.point,camera.eye_floor.xyz)*0.00011*haze));
    let base = vec3f(0.002,0.003,0.006) + fade*(0.012+grid);
    let sky = vec3f(0.002,0.003,0.006);
    let background=mix(sky,mix(base,vec3f(0.016,0.021,0.033),fog),1.-smoothstep(6000.,33000.,length(s.point.xy)));
    return Finish(vec4f(background*mix(0.25,2.6,camera.room.x),1.),vec4f(0.24,0.24,0.24,0.56),encode_normal(vec3f(0.,0.,1.)));
}

struct Ray {
    @builtin(position) clip: vec4f,
    @location(0) point: vec3f,
    @location(1) origin: vec4f,
    @location(2) axis: vec4f,
    @location(3) power: f32,
    @location(4) kind: f32,
    @location(5) @interpolate(flat) color_mask: vec4f,
    @location(6) @interpolate(flat) right_iris: vec4f,
    @location(8) @interpolate(flat) face:f32,
    @location(9) @interpolate(flat) aperture:vec4f, // half dimensions in mm, diffuse flag, reduced resolution
    @location(10) @interpolate(flat) rotations:vec4f,
    @location(11) @interpolate(flat) diffusion:vec4f, // frost, second gobo layer, reciprocal focus in mm, spread
    @location(12) @interpolate(flat) wheel:vec4f, // two offsets and adjacent layers
    @location(7) @interpolate(flat) optics: vec4f, // flux, field/beam, shadow layer, profile exponent
}

// A wash with an oblong front starts as wide as that front: its section is a circle
// swept along the long side by half the length `diffusion.w` holds, negative when that
// side is the second lens axis. The beam grows round with distance.
fn long_side(right:vec3f,axis:vec3f,spread:f32)->vec3f{
    return select(right,cross(axis,right),spread<0.);
}
// Offset from the nearest point of the sweep instead of the optical axis.
fn swept(s:Ray,radial:vec3f)->vec3f{
    let e=abs(s.diffusion.w);
    if e==0. {return radial;}
    let side=long_side(s.right_iris.xyz,s.axis.xyz,s.diffusion.w);
    return radial-side*clamp(dot(radial,side),-e,e);
}
// Square of the radius of a circle with the area of the swept section.
fn section(s:Ray,width:f32)->f32{
    return width*(width+1.2732*0.001*abs(s.diffusion.w));
}
fn panel(aperture:vec4f,spread:f32)->bool{
    return (aperture.z>0. || spread!=0.) && all(aperture.xy>vec2f(0.));
}

@vertex fn cone(@builtin(vertex_index) i:u32, @location(0) o: vec4f,
                @location(1) a:vec4f, @location(2) power:f32, @location(3) face:f32,
                @location(4) color_mask:vec4f, @location(5) right_iris:vec4f,@location(6) optics:vec4f, @location(7) aperture:vec4f,
                @location(8) rotations:vec4f,@location(9) diffusion:vec4f,@location(10) wheel:vec4f) -> Ray {
    // The grid is offset below the imported scenery. Viewed from beneath,
    // a shell ending on that grid would draw in front of the deck bottom.
    // Terminate it on the deck itself, including its multisample boundary.
    let below = camera.eye_floor.z<camera.eye_floor.w && camera.mirror.y==0.;
    let floor_z = select(camera.eye_floor.w,camera.mirror.x,below && o.z>=camera.mirror.x);
    let h = max(o.z-floor_z,0.);
    let drop = -a.z - a.w*length(a.xy);
    let e = abs(diffusion.w);
    let side = long_side(right_iris.xyz,a.xyz,diffusion.w);
    let extent = min(30000.,(h+o.w+e*abs(side.z))/max(0.001,drop));
    let u = normalize(cross(a.xyz,select(vec3f(0,0,1),vec3f(1,0,0),abs(a.z)>0.98)));
    let v = cross(a.xyz,u);
    var p:vec3f;
    var kind = 0.;
    if i < 240u {
        let uv = quad(i%6u);
        let angle = (f32(i/6u)+uv.x)*6.2831853/40.;
        let edge=(u*cos(angle)+v*sin(angle))*right_iris.w;
        let start = side*e*sign(dot(edge,side))+edge*o.w;
        let end_t = min(extent,max(0.,h+start.z)/max(0.0001,-a.z-edge.z*a.w));
        let t = uv.y*end_t;
        p = o.xyz + a.xyz*t + start + edge*t*a.w;
    } else if i < 246u {
        kind = 1.;
        // Bound only the slice crossing the floor. Projecting the entire beam
        // onto it shades large empty rectangles under steeply tilted spots.
        let reach = -a.z+a.w*length(a.xy);
        let start = max(0.,(h-o.w-e*abs(side.z)-0.5)/max(reach,0.00001));
        let span = (o.w+extent*a.w)*sqrt(max(vec2f(0.),1.-a.xy*a.xy))+e*abs(side.xy);
        let lo = min(a.xy*start,a.xy*extent)-span;
        let hi = max(a.xy*start,a.xy*extent)+span;
        p = vec3f(o.xy+mix(lo,hi,quad(i-240u)),floor_z+0.5);
        if start>extent || camera.eye_floor.z<=floor_z {p=o.xyz;}
    } else if i < 252u {
        kind = 2.;
        let uv = quad(i-246u)*2.-1.;
        let area=panel(aperture,diffusion.w);
        let x=select(u,right_iris.xyz,area);
        let y=select(v,cross(a.xyz,x),area);
        let xy=uv*select(vec2f(o.w),aperture.xy,area);
        p = o.xyz + a.xyz*face + x*xy.x + y*xy.y;
    } else {
        // Closed ends for integrating the volume, with outward winding.
        let k = i-252u;
        let far = k>=120u;
        let end = select(k%3u==1u,k%3u==2u,far);
        let angle = (f32((k%120u)/3u)+select(0.,1.,end))*6.2831853/40.;
        let edge=select(vec3f(0.),(u*cos(angle)+v*sin(angle))*right_iris.w,k%3u!=0u);
        let start = side*e*sign(dot(edge,side))+edge*o.w;
        let end_t = min(extent,max(0.,h+start.z)/max(0.0001,-a.z-edge.z*a.w));
        let t=select(0.,end_t,far);
        p = o.xyz + a.xyz*t + start + edge*t*a.w;
    }
    return Ray(camera.projection*vec4f(p,1),p,o,a,power,kind,color_mask,right_iris,face,aperture,rotations,diffusion,wheel,optics);
}

// The depth projection uses the same virtual pinhole as the outgoing beam.
// Layer -1 is an unshadowed source. Reversed depth puts nearer surfaces above
// the receiver value. The comparison sampler filters four neighbouring texels.
fn visibility(s:Ray,delta:vec3f,receiver:bool)->f32{
    // A mapped beam already tests the entire scene in the haze loop.
    if s.optics.z<0. {return select(1.,0.,blocked(s.origin.xyz,delta));}
    if receiver && blocked(s.origin.xyz,delta) {return 0.;}
    let axis=s.axis.xyz;
    let t=dot(axis,delta);
    let lens=s.origin.w+abs(s.diffusion.w);
    let shift=lens/s.axis.w;
    let near=shift+max(1.,s.face);
    let r=max(0.001,lens+t*s.axis.w);
    let u=s.right_iris.xyz;
    let uv=0.5+0.5*vec2f(dot(delta,u),dot(delta,cross(axis,u)))/r;
    let reference=near/(shift+max(0.,t-max(2.,r*0.003)));
    let depth_ref=reference+0.00002;
    let layer=i32(s.optics.z);
    let center=textureSampleCompareLevel(shadows,compare,uv,layer,depth_ref);
    // Filter receiver shadows in Studio. In-air samples retain one comparison.
    if !receiver || camera.forward_mode.w<1.5 {return center;}
    let pixel=(0.8+1.6*s.diffusion.x)/vec2f(textureDimensions(shadows));
    let a=vec2f(pixel.x,0.35*pixel.y);
    let b=vec2f(-a.y,a.x);
    return 0.2*(center+textureSampleCompareLevel(shadows,compare,uv+a,layer,depth_ref)
        +textureSampleCompareLevel(shadows,compare,uv-a,layer,depth_ref)
        +textureSampleCompareLevel(shadows,compare,uv+b,layer,depth_ref)
        +textureSampleCompareLevel(shadows,compare,uv-b,layer,depth_ref));
}

fn gobo(p:vec2f,rotation:vec2f,layer:f32,lod:f32)->f32{
    // Inverse turn in lens coordinates, then flip Y for image coordinates.
    let rotated=vec2f(dot(p,rotation),p.x*rotation.y-p.y*rotation.x);
    let uv=0.5+0.497*rotated;
    return textureSampleLevel(masks,linear_filter,uv,i32(layer),lod).r;
}

// Translate the two neighbouring slots across the aperture. The metal
// between openings blocks light even when the incoming slot is open.
fn wheel_mask(p:vec2f,rotation:vec2f,layer:f32,next:f32,offset:f32,lod:f32)->f32{
    var q=p;
    var index=layer;
    if offset>=0. {
        q.x+=2.08*offset;
        if q.x>1.04 {q.x-=2.08; index=next;}
        if dot(q,q)>1. {return 0.;}
    }
    if index<0. {return 1.;}
    return gobo(q,rotation,index,lod);
}
fn masked(s:Ray)->bool{
    return s.color_mask.w>=0. || s.diffusion.y>=0. || any(s.wheel.xy>=vec2f(0.));
}
// Radius of the blur disc relative to the beam. Rays from the whole lens meet
// at the sharp distance, so the disc has the size of the lens at the aperture.
fn defocus(s:Ray,r:f32)->f32{
    if s.diffusion.z<=0. {return 0.;}
    let t=max(0.,r-s.origin.w)/s.axis.w;
    return min(1.,s.origin.w*abs(t*s.diffusion.z-1.)/max(0.001,r));
}
fn transmission(s:Ray,radial:vec3f,r:f32)->f32{
    let d=length(radial)/max(0.001,r);
    let frost=s.diffusion.x;
    let blur=defocus(s,r);
    var amount=1.-smoothstep(s.right_iris.w*max(0.3,0.94-0.34*frost-blur),s.right_iris.w,d);
    if amount==0. || !masked(s) {return amount;}
    let u=s.right_iris.xyz;
    let v=cross(u,s.axis.xyz);
    let p=vec2f(dot(radial,u),dot(radial,v))/max(0.001,r);
    // The mask spans two radii in 128 pixels, and each level halves them.
    let softness=select(0.65,0.,camera.forward_mode.w==0.);
    let lod=min(6.5,max(mix(softness,6.5,frost),log2(max(1.,128.*blur))));
    amount*=wheel_mask(p,s.rotations.xy,s.color_mask.w,s.wheel.z,s.wheel.x,lod);
    amount*=wheel_mask(p,s.rotations.zw,s.diffusion.y,s.wheel.w,s.wheel.y,lod);
    return amount;
}

// GDTF beam and field angles specify half and tenth intensity. Fit a
// generalized Gaussian and soften just the outer edge of the proxy mesh.
fn beam_profile(s:Ray,d:f32)->f32{
    return exp2(-pow(d*s.optics.y,s.optics.w))*(1.-smoothstep(0.89,1.,d));
}

fn spot(s:Ray,delta:vec3f,normal:vec3f,roughness:f32)->f32{
    let t = dot(delta,s.axis.xyz);
    if t<0. {return 0.;}
    let radial = swept(s,delta-t*s.axis.xyz);
    let r = s.origin.w+t*s.axis.w;
    let d = length(radial)/r;
    if d>=s.right_iris.w {return 0.;}
    // The stored normal faces the observer. A receiver on
    // the opposite side of the light must not be lit through the mesh.
    let incoming=normalize(-delta);
    let incidence=dot(normal,incoming);
    if incidence<=0. {return 0.;}
    let pattern=transmission(s,radial,r);
    let lit=visibility(s,delta,true);
    if pattern*lit<=0. {return 0.;}
    // Relative exposure at the target. For constant flux, doubling the
    // illuminated radius quarters the illuminance. Soften at the aperture.
    let radius_m=(s.origin.w+t*s.axis.w/s.optics.y)*0.001;
    let distance_m=length(delta)*0.001;
    let extinction=exp(-0.055*camera.atmosphere.x*distance_m);
    if s.aperture.z>0. {
        // Approximate wide, uncollimated emission by a cosine lobe, using
        // actual throw distance rather than the huge footprint of a tube.
        let cosine=max(0.,dot(-incoming,s.axis.xyz));
        let exponent=-1./log2(inverseSqrt(1.+s.axis.w*s.axis.w));
        let lobe=pow(cosine,exponent)*(1.-smoothstep(0.55,1.,d));
        return s.optics.x*0.34*lobe*lit*extinction*incidence/(distance_m*distance_m+0.09);
    }
    let energy=s.optics.x*0.26*extinction/(section(s,radius_m)+0.045);
    // Focus keeps a flat, crisp footprint, but each emitter still pays
    // for the area it covers. A wide diffuser keeps its cosine lobe above.
    if camera.forward_mode.w==0. {return pattern*lit*energy*incidence;}
    let view=normalize(camera.eye_floor.xyz-(s.origin.xyz+delta));

    let reflected_ray=reflect(-incoming,normal);
    let exponent=mix(160.,5.,roughness);
    let gloss=pow(max(0.,dot(view,reflected_ray)),exponent)*(1.-roughness);
    return pattern*lit*beam_profile(s,d)*energy*incidence*(1.+camera.effect.z*gloss*1.25);
}

// Single-sided live cones and the mirror use a cheaper flow field.
fn shell_density(p:vec3f)->f32{
    let a=camera.atmosphere;
    let amount=a.x+plume_density(p);
    if a.y==0. {return amount;}
    let q=(p-camera.drift.xyz)*vec3f(0.0012,0.0009,0.0018)+a.w*vec3f(-0.74,0.19,-0.23);
    let flow=noise(q*0.72+vec3f(0.,0.,a.w*0.39));
    let warped=q+a.z*(flow-0.5)*vec3f(1.9,-1.7,2.4);
    let cloud=smoothstep(0.23,0.77,0.68*noise(warped)+0.32*noise(warped*3.1));
    return amount*mix(1.,0.035+3.1*cloud*cloud,a.y);
}

@fragment fn haze(s:Ray) -> @location(0) vec4f {
    let delta = s.point-s.origin.xyz;
    let t = dot(delta,s.axis.xyz);
    if t<0. || s.point.z<camera.eye_floor.w { discard; }
    let radial = swept(s,delta-t*s.axis.xyz);
    let r = s.origin.w+t*s.axis.w;
    let focus = camera.forward_mode.w==0.;
    var glow:f32;
    if s.kind>1.5 {
        var d = length(radial)/s.origin.w;
        if panel(s.aperture,s.diffusion.w){
            let lens=delta-t*s.axis.xyz;
            let p=abs(vec2f(dot(lens,s.right_iris.xyz),dot(lens,cross(s.axis.xyz,s.right_iris.xyz))))/s.aperture.xy;
            d=select(length(p),max(p.x,p.y),max(s.aperture.x,s.aperture.y)>min(s.aperture.x,s.aperture.y)*1.25);
        }
        let dir = normalize(camera.eye_floor.xyz-s.origin.xyz);
        let facing = dot(dir,s.axis.xyz);
        if d>1. || facing<=0. {discard;}
        // The beam angle is the full width at half maximum. Keep the glass
        // bright off-axis while concentrating the glare inside that angle.
        let slope = length(cross(dir,s.axis.xyz))/max(facing,0.001);
        let hot = exp2(-pow(slope/max(s.axis.w/s.optics.y,0.025),2.));
        let lens=select(4.+hot*38.,1.4+hot*2.5,s.aperture.z>0.);
        glow = select(lens,1.,focus)*(1.-smoothstep(0.94,1.,d));
    } else if s.kind>0.5 {
        if camera.eye_floor.z<=camera.eye_floor.w {discard;}
        glow = spot(s,delta,vec3f(0,0,1),camera.effect.w);
    } else {
        if s.aperture.z>0. {discard;}
        let view = normalize(camera.eye_floor.xyz-s.point);
        let facing = abs(dot(normalize(radial),view));
        let width=(s.origin.w+t*s.axis.w/s.optics.y)*0.001;
        if focus {
            let contour=1.-smoothstep(0.,0.24,facing);
            glow = s.optics.x*(0.045+0.32*contour)/(0.52+section(s,width));
        } else {
            // Side-on path length is longest at the centre of the cone.
            let chord=sqrt(max(0.,1.-facing*facing));
            let angular=facing*beam_profile(s,chord*0.82);
            // Live samples the shell. Test occlusion on the interior chord.
            let light=visibility(s,delta-radial*0.28,false);
            // Approximate the interior pattern along the viewing chord.
            var mask=1.;
            if masked(s) {
                let lateral=normalize(cross(view,s.axis.xyz)+vec3f(1e-8));
                let mid=lateral*dot(radial,lateral);
                mask=transmission(s,mid,r);
            }
            glow = light*mask*0.34*shell_density(s.point)*angular*s.optics.x*exp(-0.000068*t)/(0.37+width*2.6+section(s,width));
        }
    }
    return vec4f(white*s.color_mask.rgb*glow*s.power,1.);
}

// Hardware depth is affine across a projected plane. In a symmetric 4x
// pattern the two extreme depths therefore average to the pixel centre,
// independent of the slope and the order of the four sample locations.
// Mixing an off-centre depth with the centre ray can put a deck receiver
// behind its own occlusion plane, leaving a horizontal shadow across it.
struct Coverage {
    depths:vec4f,
    centre:f32,
    edge:bool,
}
fn coverage(p:vec2i)->Coverage {
    let d=vec4f(textureLoad(depth,p,0),textureLoad(depth,p,1),
                textureLoad(depth,p,2),textureLoad(depth,p,3));
    let near=max(max(d.x,d.y),max(d.z,d.w));
    let far=min(min(d.x,d.y),min(d.z,d.w));
    let mean=dot(d,vec4f(0.25));
    // Keep the large-gap test for two foreground and two background samples.
    let edge=far<near*0.98 || abs(near+far-2.*mean)>near*0.00005;
    return Coverage(d,select(mean,near,edge),edge);
}
fn surface_depth(p:vec2i)->f32{
    return coverage(p).centre;
}

// Keep depth, surface orientation and paint together at silhouettes. Screen
// derivatives span 2x2 quads and can mix the foreground with a distant wall.
fn illuminate(s:Ray,p:vec2i,i:i32,ro:vec3f,rd:vec3f,z:f32)->vec3f {
    if z>=distance(s.point,camera.eye_floor.xyz)+1. {return vec3f(0.);}
    let material=textureLoad(receiver,p,i);
    let rough=clamp(material.a+camera.effect.w-0.42,0.04,1.);
    let n=(textureLoad(normals,p,i).xyz*255.-128.)/127.;
    let normal=n*inverseSqrt(max(1.e-12,dot(n,n)));
    return spot(s,ro+rd*z,normal,rough)*min(vec3f(2.4),0.14+material.rgb*3.3);
}

// Intersect the viewing ray with the expanding beam, then integrate only
// the interval between the aperture, opaque geometry, floor and exit face.
@fragment fn volume(s:Ray) -> @location(0) vec4f { return transport(s,s.aperture.w>0.,s.aperture.w==0.,true); }

// Broad washes scatter in the small pass. Their light on surfaces stays at
// native resolution, where the edges of the scenery are.
@fragment fn surfaces(s:Ray) -> @location(0) vec4f { return transport(s,false,true,false); }

// The part of a viewing ray inside a cone, from the lens on. Empty as (1, -1) * 1e9.
const NOTHING=vec2f(1.e9,-1.e9);
fn cone_span(ro:vec3f,rd:vec3f,axis:vec3f,lens:f32,cut:f32)->vec2f{
    let axial=dot(rd,axis);
    let offset=dot(ro,axis);
    let radius=lens+offset*cut;
    let a=1.-axial*axial*(1.+cut*cut);
    let b=dot(ro,rd)-axial*(offset+radius*cut);
    let c=dot(ro,ro)-offset*offset-radius*radius;
    let discr=b*b-a*c;
    if discr<=0. {return NOTHING;}
    var span=vec2f(-1.e9,1.e9);
    if abs(a)<0.000001 {
        if b<0. { span.x=-c/(2.*b); }
        else if b>0. { span.y=-c/(2.*b); }
    } else {
        let entry=(-b-sqrt(discr))/a;
        let exit=(-b+sqrt(discr))/a;
        if a>0. || axial>0. { span.x=entry; }
        if a>0. || axial<0. { span.y=exit; }
    }
    return ahead(span,offset,axial);
}
// Keep where start + rate * distance is positive.
fn ahead(span:vec2f,start:f32,rate:f32)->vec2f{
    if abs(rate)<1.e-9 {return select(NOTHING,span,start>=0.);}
    let at=-start/rate;
    let kept=select(vec2f(span.x,min(span.y,at)),vec2f(max(span.x,at),span.y),rate>0.);
    return select(NOTHING,kept,kept.y>kept.x);
}
// The swept beam is convex: a cone at either end and a wedge between them.
fn beam_span(s:Ray,ro:vec3f,rd:vec3f,lens:f32,cut:f32)->vec2f{
    let axis=s.axis.xyz;
    let e=abs(s.diffusion.w);
    if e==0. {return cone_span(ro,rd,axis,lens,cut);}
    let side=long_side(s.right_iris.xyz,axis,s.diffusion.w);
    let across=cross(axis,side);
    var wedge=ahead(vec2f(-1.e9,1.e9),dot(ro,axis),dot(rd,axis));
    wedge=ahead(wedge,e-dot(ro,side),-dot(rd,side));
    wedge=ahead(wedge,e+dot(ro,side),dot(rd,side));
    let width=lens+dot(ro,axis)*cut;
    let rate=dot(rd,axis)*cut;
    wedge=ahead(wedge,width-dot(ro,across),rate-dot(rd,across));
    wedge=ahead(wedge,width+dot(ro,across),rate+dot(rd,across));
    let near=cone_span(ro-side*e,rd,axis,lens,cut);
    let far=cone_span(ro+side*e,rd,axis,lens,cut);
    return vec2f(min(wedge.x,min(near.x,far.x)),max(wedge.y,max(near.y,far.y)));
}

fn transport(s:Ray,reduced:bool,receivers:bool,air:bool) -> vec4f {
    let eye = camera.eye_floor.xyz;
    let rd = normalize(s.point-eye);
    let ro = eye-s.origin.xyz;
    let axis = s.axis.xyz;
    let slope = s.axis.w;
    let axial = dot(rd,axis);
    // Integrate only the open iris. Its cut does not concentrate flux
    // like a zoom, so shading below still uses the original beam slope.
    let cut = slope*s.right_iris.w;
    let span = beam_span(s,ro,rd,s.origin.w*s.right_iris.w,cut);

    let dimensions=textureDimensions(depth);
    let factor=select(vec2f(1.),vec2f(dimensions)/vec2f(max(dimensions/2u,vec2u(1u))),reduced);
    if span.y<=max(0.,span.x) { discard; }
    let p=vec2i(s.clip.xy*factor);
    let samples=coverage(p);
    let depths=samples.depths;
    let depth_sample=samples.centre;
    let cosine=dot(rd,camera.forward_mode.xyz);
    let z=5./max(0.000001,depth_sample*cosine);
    var surface=vec3f(0.);
    if receivers && camera.effect.y>0. && depth_sample>0. {
        if samples.edge {
            for(var i=0;i<4;i++){
                if depths[i]>0. {
                    surface+=0.25*illuminate(s,p,i,ro,rd,5./max(0.000001,depths[i]*cosine));
                }
            }
        } else {
            surface=illuminate(s,p,0,ro,rd,z);
        }
    }
    let tint=white*s.color_mask.rgb*s.power;
    if !air || (camera.atmosphere.x==0. && camera.counts.y==0.) || camera.forward_mode.w==0. ||
       (camera.forward_mode.w<1.5 && s.aperture.z==0.) {
        return vec4f(tint*surface,depth_sample);
    }
    var lo = max(0.,span.x);
    var hi = min(min(distance(s.point,eye),z),span.y);
    if rd.z>0. { lo=max(lo,(camera.eye_floor.w-eye.z)/rd.z); }
    if rd.z<0. { hi=min(hi,(camera.eye_floor.w-eye.z)/rd.z); }
    if hi<=lo {return vec4f(tint*surface,depth_sample);}
    if s.aperture.z>0. {
        // Local soft scatter around a diffuser. The nearest point along
        // the clipped segment keeps the halo behind foreground objects.
        let q=ro+rd*clamp(-dot(ro,rd),lo,hi);
        let distance2=dot(q,q)*1.e-6;
        let axial_mm=dot(q,axis);
        let radial=length(q-axial_mm*axis)/max(1.,s.origin.w+axial_mm*slope);
        if blocked(s.origin.xyz,q) {return vec4f(tint*surface,depth_sample);}
        let halo=0.021*s.optics.x*camera.atmosphere.x*exp(-distance2*1.6)
            * (1.-smoothstep(0.3,1.,radial))*min(1.,(hi-lo)*0.004)/(0.09+distance2);
        return vec4f(tint*(surface+halo),depth_sample);
    }
    let steps=select(select(6,14,s.optics.x>0.12 || masked(s)),select(36,64,camera.counts.z>1.),camera.counts.z>0.);
    let step = (hi-lo)/f32(steps);
    // Stable sub-step jitter avoids rings when looking down the optical axis.
    let jitter = fract(camera.counts.w+0.32*(fract(52.982*fract(dot(s.clip.xy,vec2f(0.06711,0.005838))))-0.5));
    var scatter = 0.;
    for(var i=0;i<steps;i++){
        let p = eye+rd*(lo+(f32(i)+jitter)*step);
        let t = dot(p-s.origin.xyz,axis);
        let across = swept(s,p-s.origin.xyz-axis*t);
        let radial = length(across)/(s.origin.w+t*slope);
        let pattern=transmission(s,across,s.origin.w+t*slope);
        let energy=visibility(s,p-s.origin.xyz,false)*pattern;
        if energy>0. {
            let width=(s.origin.w+t*slope/s.optics.y)*0.001;
            let attenuation=0.037*s.optics.x*exp(-0.000035*t)/(0.048+section(s,width));
            var fog:f32;
            if steps==6 { fog=shell_density(p); } else { fog=density(p); }
            scatter += fog*beam_profile(s,radial)*attenuation*energy;
        }
    }
    // Reduce the thickness of the near-camera fog when surrounded by light.
    let mu=clamp(-axial,-1.,1.);
    let phase=0.54+0.46*pow(1.25/(1.25-mu),1.5);
    let path=(hi-lo)*0.001;
    let forward=phase*exp(-0.018*camera.atmosphere.x*lo*0.001)
        /sqrt(1.+pow(path*1.85,2.));
    return vec4f(tint*(surface+scatter*step*0.0034*forward),depth_sample);
}

@vertex fn screen(@builtin(vertex_index) i:u32)->@builtin(position) vec4f{
    return vec4f(f32((i<<1u)&2u)*2.-1.,f32(i&2u)*2.-1.,0.,1.);
}

// Estimate contact in the receiver's tangent frame. A screen-space
// depth difference alone treats a sloping plane as its own occluder.
@fragment fn contact(@builtin(position) pos:vec4f)->@location(0) vec4f{
    let p=vec2i(pos.xy);
    let depth0=textureLoad(depth,p,0);
    if depth0<=0. {discard;}
    let z=5./depth0;
    let size=vec2f(textureDimensions(depth));
    let forward=camera.forward_mode.xyz;
    let proj=transpose(camera.projection);
    let x=proj[0].xyz-forward*dot(proj[0].xyz,forward);
    let y=proj[1].xyz-forward*dot(proj[1].xyz,forward);
    let dx=x*(2./(size.x*dot(x,x)));
    let dy=y*(-2./(size.y*dot(y,y)));
    let ray=forward+dx*(pos.x-size.x*0.5)+dy*(pos.y-size.y*0.5);
    let normal=(textureLoad(normals,p,0).xyz*255.-128.)/127.;
    let reach=160.;
    let radius=clamp(reach/(z*length(dy)),2.,52.);
    var occlusion=0.;
    // Golden-angle disk, concentrated near the contact point. Vary the
    // orientation per pixel to avoid displaced copies of thin objects.
    let phi=6.283185*fract(52.982*fract(dot(pos.xy,vec2f(0.06711,0.005838))));
    var direction=vec2f(cos(phi),sin(phi));
    let turn=mat2x2f(vec2f(-0.737369,0.67549),vec2f(-0.67549,-0.737369));
    for(var i=0;i<20;i++){
        let f=(f32(i)+0.5)/20.;
        let step=vec2i(round(direction*(1.+f*f*(radius-1.))));
        direction=turn*direction;
        let q=p+step;
        if any(q<vec2i(0)) || any(q>=vec2i(size)) {continue;}
        let other=5./max(textureLoad(depth,q,0),0.000001);
        let delta=ray*(other-z)+(dx*f32(step.x)+dy*f32(step.y))*other;
        let dist=length(delta);
        let cosine=dot(normal,delta)/max(dist,0.1);
        occlusion+=max(0.,cosine-0.05)*(1.-smoothstep(0.,reach,dist));
    }
    return vec4f(0.,0.,0.,min(0.6,occlusion*(1.45/20.)));
}

// Mirror the rig across the dominant horizontal stage surface. Require
// agreement with the camera depth so the reflection stays on the deck.
@fragment fn mist(@builtin(position) pos:vec4f)->@location(0) vec4f {
    let uv=pos.xy/vec2f(textureDimensions(depth));
    let proj=transpose(camera.projection);
    let ndc=uv*vec2f(2.,-2.)+vec2f(-1.,1.);
    let ray=camera.forward_mode.xyz+proj[0].xyz*ndc.x/dot(proj[0].xyz,proj[0].xyz)
                                +proj[1].xyz*ndc.y/dot(proj[1].xyz,proj[1].xyz);
    let rd=normalize(ray);
    let end=min(36000.,5.*length(ray)/max(surface_depth(vec2i(pos.xy)),0.00001));
    var sum=0.;
    for(var i=0u;i<u32(camera.counts.y);i++){
        let p=camera.plumes[i];
        let v=p[1].xyz;
        let relative=p[0].xyz-camera.eye_floor.xyz;
        let a=dot(v,rd);
        let age=clamp((a*dot(relative,rd)-dot(v,relative))*0.001/max(0.001,dot(v,v)-a*a),0.,5.);
        let t=clamp(dot(relative,rd)+age*a*1000.,0.,end);
        let point=camera.eye_floor.xyz+t*rd;
        let fog=plume_density(point);
        sum=max(sum,fog*(0.5+noise((point-camera.drift.xyz)*0.004)));
    }
    return vec4f(vec3f(0.65,0.76,1.)*sum*(0.016+0.23*camera.room.x),1.);
}

@fragment fn reflection(@builtin(position) pos:vec4f)->@location(0) vec4f{
    let uv=pos.xy/vec2f(textureDimensions(depth));
    let proj=transpose(camera.projection);
    let ndc=uv*vec2f(2.,-2.)+vec2f(-1.,1.);
    let ray=camera.forward_mode.xyz+proj[0].xyz*ndc.x/dot(proj[0].xyz,proj[0].xyz)
                                +proj[1].xyz*ndc.y/dot(proj[1].xyz,proj[1].xyz);
    let camera_z=surface_depth(vec2i(pos.xy));
    if camera_z<=0. || ray.z>=0. { discard; }
    let height=camera.eye_floor.z-camera.mirror.x;
    let error=abs(height+ray.z*(5./camera_z));
    let tolerance=max(2.,abs(5./camera_z)*0.7/f32(textureDimensions(depth).y));
    if error>tolerance {discard;}
    let rough=clamp(textureLoad(receiver,vec2i(pos.xy),0).a+camera.effect.w-0.48,0.,1.);
    let angle=clamp(-normalize(ray).z,0.,1.);
    let fresnel=0.09+0.91*pow(1.-angle,4.);
    let spread=rough*rough*vec2f(0.018,0.072);
    let count=select(6,16,camera.forward_mode.w>1.);
    var light=vec3f(0.);
    for(var i=0;i<count;i++){
        let phi=f32(i)*2.399963;
        let offset=sqrt((f32(i)+0.5)/f32(count))*vec2f(cos(phi),sin(phi))*spread;
        light+=textureSampleLevel(secondary,linear_filter,clamp(uv+offset,vec2f(0.002),vec2f(0.998)),0.).rgb;
    }
    let amount=camera.effect.z*fresnel*(1.-0.75*rough)*0.65;
    return vec4f(light*amount/f32(count),1.);
}


// Resolve broad lights without bleeding a bright far receiver across an
// occluding foreground edge. Alpha stores reversed depth from the small pass.
@fragment fn resolve_wash(@builtin(position) pos:vec4f)->@location(0) vec4f{
    let size=textureDimensions(secondary);
    let coord=pos.xy*vec2f(size)/vec2f(textureDimensions(depth))-0.5;
    let base=vec2i(floor(coord));
    let f=fract(coord);
    let receiver=surface_depth(vec2i(pos.xy));
    var total=vec3f(0.);
    var weight=0.;
    for(var i=0u;i<4u;i++){
        let step=vec2i(vec2u(i&1u,i>>1u));
        let q=textureLoad(secondary,clamp(base+step,vec2i(0),vec2i(size)-1),0);
        let w=select(1.-f,f,step==vec2i(1));
        let near=abs(receiver-q.w)<max(0.0000003,receiver*0.04);
        let k=w.x*w.y*select(0.,1.,near || all(q.rgb==vec3f(0.)));
        total+=q.rgb*k;
        weight+=k;
    }
    return vec4f(total/max(0.001,weight),1.);
}
