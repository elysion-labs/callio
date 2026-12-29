// Rockets, their bursts and golden dust. Everything here only gives light.

const TAU = 6.2831853;
const RISE = 0.9;
const LIFE = 2.6;

struct Uniforms {
    // Where each bursts as shares of the box, when, and how large.
    shells: array<vec4f, 14>,
    colors: array<vec4f, 5>,
}

fn hash(n: f32) -> f32 {
    return fract(sin(n * 127.1 + 11.7) * 43758.5453);
}

// How far `p` is from the line between `a` and `b`, and how far along it is.
fn line(p: vec2f, a: vec2f, b: vec2f) -> vec2f {
    let way = b - a;
    let share = clamp(dot(p - a, way) / max(dot(way, way), 1e-3), 0.0, 1.0);
    return vec2f(length(p - a - way * share), share);
}

fn rocket(p: vec2f, goal: vec2f, t: f32, color: vec3f) -> vec3f {
    let left = 1.0 - (t + RISE) / RISE;
    let head = vec2f(goal.x + 5.0 * sin(left * 9.0) * left, mix(goal.y, nsh.size.y + 30.0, left * left));
    let d = p - head;
    let spark = exp(-dot(d, d) / 9.0) * 1.6 + exp(-dot(d, d) / 160.0) * 0.4;
    // The tail flickers behind it.
    let tail = 30.0 + 90.0 * left;
    var trail = 0.0;
    if (d.y > 0.0 && d.y < tail) {
        let wide = 1.1 + d.y * 0.03;
        let flicker = 0.6 + 0.4 * hash(floor(p.y / 3.0) + floor(nsh.time * 30.0));
        trail = exp(-d.x * d.x / (wide * wide)) * pow(1.0 - d.y / tail, 1.5) * flicker;
    }
    return mix(color, vec3f(1.0), 0.5) * spark + color * trail;
}

fn burst(p: vec2f, middle: vec2f, t: f32, size: f32, seed: f32) -> vec3f {
    let first = uniforms.colors[i32(seed) % 5].rgb;
    let second = uniforms.colors[(i32(seed) * 2 + 1) % 5].rgb;
    let reach = min(nsh.size.x * 1.15, nsh.size.y) * 0.31 * size;
    let open = reach * (1.0 - exp(-3.2 * t));
    let fall = reach * 0.085 * t * t;
    let q = p - middle;
    let r = length(q);
    // A flash that lights the sky.
    var light = mix(first, vec3f(1.0), 0.6) * exp(-r * r / (reach * reach * 0.02)) * exp(-9.0 * t) * 2.0;
    light += first * exp(-r / (reach * 0.55)) * exp(-3.0 * t) * 0.3;
    if (r > reach * 1.35 + fall + 20.0) {
        return light;
    }
    let fade = pow(max(1.0 - t / LIFE, 0.0), 1.4);
    let angle = atan2(q.y - fall, q.x) / TAU + 1.0;
    for (var ring = 0; ring < 4; ring++) {
        let k = f32(ring);
        let count = 9.0 + 6.0 * k;
        let turn = hash(seed * 7.0 + k);
        let place = floor(fract(angle + turn) * count);
        let own = place + 40.0 * k + 200.0 * seed;
        let to = (place + 0.5 + 0.5 * (hash(own) - 0.5)) / count - turn;
        let way = vec2f(cos(to * TAU), sin(to * TAU));
        let speed = (0.3 + 0.23 * k) * (0.88 + 0.24 * hash(own + 0.5));
        let head = way * open * speed + vec2f(0.0, fall);
        let before = max(t - 0.16 - 0.1 * t, 0.0);
        let start = way * reach * (1.0 - exp(-3.2 * before)) * speed
            + vec2f(0.0, reach * 0.085 * before * before);
        let near = line(q, start, head);
        let wide = 1.0 + 0.7 * near.y;
        let core = exp(-near.x * near.x / (wide * wide)) * (0.15 + 0.85 * near.y * near.y);
        let halo = exp(-near.x / 5.0) * 0.16 * near.y;
        // The stars glitter before they die.
        let glitter = mix(1.0, 0.35 + 1.1 * hash(own + floor(nsh.time * 16.0)), smoothstep(0.7, 1.5, t));
        let color = mix(first, second, step(1.5, k));
        let hot = mix(color, vec3f(1.0), 0.55 * near.y * exp(-1.6 * t));
        light += (hot * core * 1.35 + color * halo) * fade * glitter;
    }
    return light;
}

// Gold that sinks and glitters.
fn dust(p: vec2f) -> vec3f {
    let shown = smoothstep(3.4, 6.0, nsh.time);
    if (shown <= 0.0) {
        return vec3f(0.0);
    }
    var light = 0.0;
    for (var layer = 0; layer < 2; layer++) {
        let k = f32(layer);
        let cell = 52.0 + 30.0 * k;
        let moved = vec2f(p.x + 9.0 * sin(nsh.time * 0.7 + p.y * 0.012 + k), p.y - nsh.time * (26.0 + 16.0 * k));
        let at = floor(moved / cell);
        let own = at.x * 17.0 + at.y * 113.0 + 7.0 * k;
        let spot = (at + 0.2 + 0.6 * vec2f(hash(own), hash(own + 3.0))) * cell;
        let d = moved - spot;
        let blink = 0.5 + 0.5 * sin(nsh.time * (2.0 + 3.0 * hash(own + 5.0)) + TAU * hash(own + 9.0));
        let wide = 1.0 + 0.7 * k;
        light += (exp(-dot(d, d) / (wide * wide)) + 0.2 * exp(-length(d) / 4.0)) * blink * step(0.35, hash(own + 1.0));
    }
    return uniforms.colors[0].rgb * light * shown * 0.8;
}

fn shade(uv: vec2f) -> vec4f {
    let p = uv * nsh.size;
    var light = dust(p);
    for (var i = 0; i < 14; i++) {
        let shell = uniforms.shells[i];
        let t = nsh.time - shell.z;
        if (t < -RISE || t > LIFE) {
            continue;
        }
        let middle = shell.xy * nsh.size;
        if (t < 0.0) {
            light += rocket(p, middle, t, uniforms.colors[0].rgb);
        } else {
            light += burst(p, middle, t, shell.w, f32(i));
        }
    }
    let bright = max(light.r, max(light.g, light.b));
    let shown = min(bright, 1.0);
    return vec4f(light / max(bright, 1e-4), shown);
}
