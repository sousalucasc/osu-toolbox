// Shaders of the skin preview. Pixels count from the picture's top left.

struct Target { size: vec2f, corner: f32 }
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
    // right edge, height, level, cover
    @location(2) shape: vec4f,
    // tint.rgb, top edge
    @location(3) tint: vec4f,
) -> SpriteOut {
    var corners = array<vec2f, 6>(
        vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0),
        vec2f(0.0, 1.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0));
    // Half a texel around the image, where it fades to nothing, unless the
    // image is cut there.
    let texel = mix(vec2f(-0.5, tint.w), vec2f(shape.x, shape.y + 0.5), corners[vertex]);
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

// Over the whole finished picture, to round its corners.

struct CornerOut {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) size: vec2f,
    @location(1) @interpolate(flat) radius: f32,
}

@vertex
fn corner_vertex(@builtin(vertex_index) vertex: u32) -> CornerOut {
    var corners = array<vec2f, 6>(
        vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0),
        vec2f(0.0, 1.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0));
    var out: CornerOut;
    out.position = clip(corners[vertex] * target_.size);
    out.size = target_.size;
    out.radius = target_.corner;
    return out;
}

@fragment
fn corner_fragment(in: CornerOut) -> @location(0) vec4f {
    let middle = in.size / 2.0;
    let into_corner = abs(in.position.xy - middle) - middle + in.radius;
    // The second line is for the pixels in no corner, or a radius of 0 would
    // make the whole picture see-through.
    let outside = length(max(into_corner, vec2f(0.0)))
        + min(max(into_corner.x, into_corner.y), 0.0)
        - in.radius;
    return vec4f(0.0, 0.0, 0.0, clamp(0.5 - outside, 0.0, 1.0));
}

// Depth steps of 1/255: 0 is outside.
@group(1) @binding(0) var depths: texture_2d<f32>;

@fragment
fn shape_fragment(in: ShapeOut) -> @location(0) vec4f {
    let stored = textureLoad(depths, vec2i(floor(in.position.xy)) - in.corner, 0).r;
    let depth = i32(round(stored * 255.0));
    if depth == 0 {
        discard;
    }
    return textureLoad(colors, vec2i(depth, in.row), 0);
}

// A segment of a slider body and its round ends, drawn into the body's own
// texture. Where capsules overlap, the blend keeps the deepest.

struct CapsuleOut {
    @builtin(position) position: vec4f,
    // start.xy, end.xy
    @location(0) @interpolate(flat) ends: vec4f,
    @location(1) @interpolate(flat) radius: f32,
}

@vertex
fn capsule_vertex(
    @builtin(vertex_index) vertex: u32,
    // start.xy, end.xy, in pixels of the texture
    @location(0) ends: vec4f,
    // radius, texture size.xy
    @location(1) shape: vec4f,
) -> CapsuleOut {
    var corners = array<vec2f, 6>(
        vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0),
        vec2f(0.0, 1.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0));
    let low = min(ends.xy, ends.zw) - shape.x - 1.0;
    let high = max(ends.xy, ends.zw) + shape.x + 1.0;
    let pixel = mix(low, high, corners[vertex]);
    let p = pixel / shape.yz * 2.0 - 1.0;
    var out: CapsuleOut;
    out.position = vec4f(p.x, -p.y, 0.0, 1.0);
    out.ends = ends;
    out.radius = shape.x;
    return out;
}

@fragment
fn capsule_fragment(in: CapsuleOut) -> @location(0) vec4f {
    let start = in.ends.xy;
    let along = in.ends.zw - start;
    let t = clamp(dot(in.position.xy - start, along) / max(dot(along, along), 1e-6), 0.0, 1.0);
    let depth = 1.0 - distance(in.position.xy, start + t * along) / in.radius;
    if depth <= 0.0 {
        discard;
    }
    // The same steps as the CPU's `depth_step`.
    let step = 1.0 + min(floor(depth * 254.0 + 0.001), 254.0);
    return vec4f(step / 255.0, 0.0, 0.0, 1.0);
}
