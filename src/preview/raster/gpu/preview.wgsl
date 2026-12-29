// Shaders of the skin preview. Pixels count from the picture's top left.

struct Target { size: vec2f }
@group(0) @binding(0) var<uniform> target_: Target;
@group(1) @binding(0) var image: texture_2d<f32>;

fn clip(pixel: vec2f) -> vec4f {
    let p = pixel / target_.size * 2.0 - 1.0;
    return vec4f(p.x, -p.y, 0.0, 1.0);
}

struct SpriteOut {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) tint: vec3f,
    @location(2) @interpolate(flat) cover: f32,
    @location(3) @interpolate(flat) level: u32,
}

@vertex
fn sprite_vertex(
    @builtin(vertex_index) vertex: u32,
    // at.xy, step, flip
    @location(0) place: vec4f,
    // cos, sin, origin.xy
    @location(1) turn: vec4f,
    // size.xy, level, cover
    @location(2) shape: vec4f,
    @location(3) tint: vec4f,
) -> SpriteOut {
    var corners = array<vec2f, 6>(
        vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0),
        vec2f(0.0, 1.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0));
    // Half a texel around the image, where it fades to nothing.
    let texel = corners[vertex] * (shape.xy + 1.0) - 0.5;
    let local = (texel - turn.zw) * vec2f(place.w, 1.0) * place.z;
    let pixel = place.xy + vec2f(
        local.x * turn.x - local.y * turn.y,
        local.x * turn.y + local.y * turn.x);
    var out: SpriteOut;
    out.position = clip(pixel);
    out.uv = texel - 0.5;
    out.tint = tint.rgb;
    out.cover = shape.w;
    out.level = u32(shape.z);
    return out;
}

fn texel_at(at: vec2i, size: vec2i, level: u32) -> vec4f {
    if any(at < vec2i(0)) || any(at >= size) {
        return vec4f(0.0);
    }
    return textureLoad(image, at, i32(level));
}

@fragment
fn sprite_fragment(in: SpriteOut) -> @location(0) vec4f {
    let size = vec2i(textureDimensions(image, i32(in.level)));
    let low = floor(in.uv);
    let part = in.uv - low;
    let at = vec2i(low);
    let top = mix(texel_at(at, size, in.level), texel_at(at + vec2i(1, 0), size, in.level), part.x);
    let bottom = mix(texel_at(at + vec2i(0, 1), size, in.level), texel_at(at + vec2i(1, 1), size, in.level), part.x);
    let color = mix(top, bottom, part.y);
    return vec4f(color.rgb * in.tint, color.a * in.cover);
}

struct ShapeOut {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) corner: vec2i,
    @location(1) @interpolate(flat) row: i32,
}

@group(2) @binding(0) var colors: texture_2d<f32>;

@vertex
fn shape_vertex(
    @builtin(vertex_index) vertex: u32,
    // left, top, width, height
    @location(0) rect: vec4f,
    @location(1) row: vec4f,
) -> ShapeOut {
    var corners = array<vec2f, 6>(
        vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0),
        vec2f(0.0, 1.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0));
    var out: ShapeOut;
    out.position = clip(rect.xy + corners[vertex] * rect.zw);
    out.corner = vec2i(rect.xy);
    out.row = i32(row.x);
    return out;
}

@group(1) @binding(0) var depths: texture_2d<u32>;

@fragment
fn shape_fragment(in: ShapeOut) -> @location(0) vec4f {
    let depth = textureLoad(depths, vec2i(floor(in.position.xy)) - in.corner, 0).r;
    if depth == 0u {
        discard;
    }
    return textureLoad(colors, vec2i(i32(depth), in.row), 0);
}
