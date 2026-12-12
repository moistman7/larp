Buffer<uint> splits : register(t3);
RWBuffer<uint> found_splits : register(u0);

cbuffer Layout : register(b1) {
    float band_left;
    float band_right;
    uint mode;
};

groupshared uint covered[16];
groupshared bool preserve_panel;
groupshared float4 background;

void inspect_edges(uint width, uint height) {
    background = 0;
    preserve_panel = false;
    if (height < 5)
        return;

    float4 corner = plane.Load(int3(0, 0, 0));
    bool uniform_fade = corner.a > 0 && corner.a < 1;
    bool left_panel = true;
    bool right_panel = true;
    [unroll]
    for (uint band = 0; band < 5; ++band) {
        uint y = (height - 1) * (2 * band + 1) / 10;
        float4 left = plane.Load(int3(0, y, 0));
        float4 right = plane.Load(int3(width - 1, y, 0));
        uniform_fade = uniform_fade && all(left == corner) && all(right == corner);
        left_panel = left_panel && left.a != 0;
        right_panel = right_panel && right.a != 0;
    }
    if (uniform_fade)
        background = corner;
    else
        preserve_panel = left_panel || right_panel;
}

bool clear_column_pixel(uint x, uint y) {
    float4 pixel = plane.Load(int3(x, y, 0));
    return background.a == 0 ? pixel.a == 0 : all(pixel == background);
}

uint seam(uint i, uint width) {
    const float candidates[8] = { 0.25, 0.28, 0.22, 0.31, 0.19, 0.35, 0.15, 0.10 };
    float span = band_right - band_left;
    uint x = clamp((uint)round(candidates[i % 8] * span * width), 1u, width - 1);
    return i < 8 ? x : width - x;
}

// Adjacent background columns protect bilinear samples on both sides of a cut.
[numthreads(16, 8, 1)]
void find_splits(uint3 id : SV_GroupThreadID, uint index : SV_GroupIndex) {
    uint width, height;
    plane.GetDimensions(width, height);
    if (width < 4) {
        if (index == 0) { found_splits[0] = 0; found_splits[1] = width; found_splits[2] = 0; }
        return;
    }
    uint x = seam(id.x, width);
    if (id.y == 0) covered[id.x] = 0;
    if (index == 0) inspect_edges(width, height);
    GroupMemoryBarrierWithGroupSync();
    if (index == 0) found_splits[2] = background.a != 0 ? 1 : 0;
    if (preserve_panel) {
        if (index == 0) { found_splits[0] = 0; found_splits[1] = width; }
        return;
    }
    for (uint y = id.y; y < height; y += 8) {
        if (!clear_column_pixel(x - 1, y) || !clear_column_pixel(x, y)) {
            InterlockedOr(covered[id.x], 1);
            break;
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if (index < 2) {
        uint cut = index == 0 ? 0 : width;
        for (uint i = index * 8; i < (index + 1) * 8; ++i) {
            if (covered[i] == 0) { cut = seam(i, width); break; }
        }
        found_splits[index] = cut;
    }
}

float4 center_hud(float2 uv) {
    uint width, height;
    plane.GetDimensions(width, height);
    uint2 split = uint2(splits[0], splits[1]);
    if (split.x == 0 && split.y == width)
        return plane.SampleLevel(stretch, uv, 0);

    float2 cut = float2(split) / width;
    float4 fade = splits[2] != 0 ? plane.Load(int3(0, 0, 0)) : 0;
    float fade_transmission = 1 - fade.a;
    float4 hud = fade;
    if (uv.x >= cut.x && uv.x <= cut.y)
        hud = plane.SampleLevel(stretch, uv, 0);
    float left = uv.x - band_left;
    if (left >= 0 && left < cut.x) {
        float4 group = plane.SampleLevel(stretch, float2(left, uv.y), 0);
        // Both samples already contain the fade. Blend only the underlying HUD contribution.
        hud = group + (hud - fade) * ((1 - saturate(group.a)) / fade_transmission);
    }
    float right = uv.x + 1 - band_right;
    if (right > cut.y && right <= 1) {
        float4 group = plane.SampleLevel(stretch, float2(right, uv.y), 0);
        hud = group + (hud - fade) * ((1 - saturate(group.a)) / fade_transmission);
    }
    return hud;
}

float4 texel_hud(Corner c) : SV_Target {
    if (mode == 2)
        return apply_color(center_hud(c.uv), c.uv, c.at.xy);
    float x = (c.uv.x - band_left) / (band_right - band_left);
    if (x < 0 || x > 1)
        return 0;
    return apply_color(plane.SampleLevel(stretch, float2(x, c.uv.y), 0), float2(x, c.uv.y), c.at.xy);
}
