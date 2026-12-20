@group(0) @binding(0) var history: texture_2d_array<f32>;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) count: u32,
}

@vertex
fn vertex(@builtin(vertex_index) i: u32, @builtin(instance_index) count: u32) -> Vertex {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Vertex(vec4f(uv * 2.0 - 1.0, 0.0, 1.0), count);
}

// Match the offline PNG resolve in export.rs.
@fragment
fn resolve(v: Vertex) -> @location(0) vec4f {
    var sum = vec4f(0.0);
    for (var i = 0u; i < v.count; i++) {
        let c = textureLoad(history, vec2i(v.position.xy), i32(i), 0);
        sum += c * c;
    }
    return sqrt(sum / f32(v.count));
}
