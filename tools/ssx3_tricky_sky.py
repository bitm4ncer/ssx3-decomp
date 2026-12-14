"""Convert a Tricky sky dome to the retail SSX 3 SkyBox instance contract."""

from __future__ import annotations

import math
import struct

from ssx3_interactives import prefab_bounds
from ssx3_models import pack_instance, pack_model
from ssx3_world_archive import _records, replace_single_stream_location, shared_next_id
from ssx3_world_build import pack_resource
from ssx3_world_probe import decode_stream, read_sdb
from tricky_assets import FormatError, parse_pbd, read_cofb_member
from tricky_models import parse_prefabs
from tricky_ssh import parse_shps, to_world_ssh


#: The cap's texture: its side in texels, and how far from its middle the
#: sky's rim lies (as a part of the side). Past the rim it repeats the rim.
CAP_SIDE = 64
CAP_REACH = 0.47
#: How many top rows of a sky texture make the rim's colour, and over how
#: many degrees the rim's colours are averaged.
CAP_ROWS = 3
CAP_BLUR = 24


def _texels(body: bytes) -> tuple[int, int, list[tuple[int, int, int]]]:
    """An 8-bit Tricky texture as (width, height, RGB per texel)."""
    size = int.from_bytes(body[1:4], "little")
    width, height = struct.unpack_from("<2H", body, 4)
    if body[0] != 2 or size != 16 + width * height or len(body) < size + 16 + 1024:
        raise FormatError("sky texture is not an 8-bit indexed Tricky texture")
    if struct.unpack_from("<I", body, 12)[0] & 0x2000 or struct.unpack_from("<I", body, size + 12)[0] & 0x2000:
        raise FormatError("sky texture is swizzled")
    palette = body[size + 16:size + 16 + 1024]
    return width, height, [tuple(palette[4 * i:4 * i + 3]) for i in body[16:size]]


def rim_colours(model: dict, materials: dict[int, int], textures: dict[int, bytes],
                top: float, epsilon: float) -> list[tuple[float, float, float]] | None:
    """The colour of the sky's upper rim for each of 360 degrees around it:
    the top rows of the textures there, averaged over `CAP_BLUR` degrees."""
    ring: list[tuple[float, float, float] | None] = [None] * 360
    for part in model["objects"]:
        for mesh in part["meshes"]:
            edge = {}
            for chunk in mesh["chunks"]:
                for position, uv in zip(chunk["positions"], chunk["uv"]):
                    if abs(position[2] - top) <= epsilon:
                        edge[(position[0], position[1])] = uv[0]
            if len(edge) < 2:
                continue
            texture = textures.get(materials.get(mesh["material"], -1))
            if texture is None:
                return None
            width, height, texels = _texels(texture)
            rows = min(CAP_ROWS, height)
            middle = math.atan2(sum(p[1] for p in edge), sum(p[0] for p in edge))
            # (degrees from the mesh's middle, u), in order around the rim
            points = sorted(((math.degrees(math.atan2(p[1], p[0]) - middle) + 180) % 360 - 180, u)
                            for p, u in edge.items())
            turn = math.degrees(middle)
            for (a0, u0), (a1, u1) in zip(points, points[1:]):
                # Every whole degree the segment touches, so that none is left out.
                for degree in range(int(math.floor(a0 + turn)), int(math.ceil(a1 + turn)) + 1):
                    t = min(1., max(0., (degree - turn - a0) / (a1 - a0))) if a1 > a0 else 0.
                    x = min(width - 1, max(0, int((u0 + (u1 - u0) * t) * width)))
                    colour = [sum(texels[y * width + x][i] for y in range(rows)) / rows for i in range(3)]
                    ring[degree % 360] = tuple(colour)
    if any(colour is None for colour in ring):
        return None
    half = CAP_BLUR // 2
    return [tuple(sum(ring[(a + d) % 360][i] for d in range(-half, half + 1)) / (2 * half + 1) for i in range(3))
            for a in range(360)]


def cap_texture(ring: list[tuple[float, float, float]], like: bytes) -> bytes:
    """A texture for the cap, seen from below with +x to the right: the rim's
    colours at the rim, running into their mean at the zenith. Its header
    fields are those of `like`, a texture of the same sky."""
    mean = [sum(colour[i] for colour in ring) / 360 for i in range(3)]
    pixels = []
    for y in range(CAP_SIDE):
        for x in range(CAP_SIDE):
            dx, dy = (x + .5) / CAP_SIDE - .5, (y + .5) / CAP_SIDE - .5
            reach = min(1., math.hypot(dx, dy) / CAP_REACH)
            angle = math.degrees(math.atan2(dy, dx)) % 360
            lower, part = int(angle) % 360, angle - int(angle)
            rim = [ring[lower][i] * (1 - part) + ring[(lower + 1) % 360][i] * part for i in range(3)]
            # Smooth at both ends: no crease at the rim, none at the zenith.
            weight = reach * reach * (3 - 2 * reach)
            pixels.append(tuple(mean[i] + (rim[i] - mean[i]) * weight for i in range(3)))
    # At most 256 colours: coarser steps until they fit.
    step = 1
    while True:
        colours = sorted({tuple(min(255, int(round(v / step)) * step) for v in pixel) for pixel in pixels})
        if len(colours) <= 256:
            break
        step += 1
    index = {colour: i for i, colour in enumerate(colours)}
    size = 16 + CAP_SIDE * CAP_SIDE
    like_size = int.from_bytes(like[1:4], "little")
    alpha = like[like_size + 16 + 3]
    head = bytearray(like[:16])
    head[1:4] = size.to_bytes(3, "little")
    struct.pack_into("<2H", head, 4, CAP_SIDE, CAP_SIDE)
    body = bytes(index[tuple(min(255, int(round(v / step)) * step) for v in pixel)] for pixel in pixels)
    palette = bytearray(1024)
    for i, colour in enumerate(colours):
        palette[4 * i:4 * i + 4] = bytes(colour) + bytes([alpha])
    return bytes(head) + body + like[like_size:like_size + 16] + bytes(palette)


def close_upper_sky(model: dict, materials: dict[int, int] | None = None,
                    textures: dict[int, bytes] | None = None) -> tuple[int, bytes | None]:
    """Close the open upper rim of Tricky's sky cylinder.

    Tricky's sky mesh has a horizon ring and a textured ground cap. Its upper
    rim is open (19 degrees above the horizon); Tricky clears the frame to
    the sky's colour, the SSX3 sky painter otherwise exposes the black clear
    buffer. The rim is closed at its existing height by one new mesh with a
    texture of its own (`cap_texture`): the colours of the rim, running into
    one colour at the zenith. Drawing the cap with the ring's own textures
    stretched their top row of texels into streaks.

    Returns the number of triangles and the cap's texture; the new mesh uses
    the material index after the model's last. Without `materials` and
    `textures` (texture per material, body per texture), or when the rim's
    colours cannot be read, the cap continues each mesh's top texture row
    as before and no texture is returned.
    """
    vertices = [v for part in model["objects"] for mesh in part["meshes"]
                for chunk in mesh["chunks"] for v in chunk["positions"]]
    if not vertices:
        return 0, None
    top = max(v[2] for v in vertices)
    epsilon = max(abs(model["scale"][2]) / 16384., 0.001)
    if any(abs(v[2] - top) <= epsilon and math.hypot(v[0], v[1]) <= epsilon
           for v in vertices):
        return 0, None  # the source already closes its upper rim
    ring = rim_colours(model, materials, textures, top, epsilon) if materials and textures else None
    texture = None
    if ring is not None:
        used = [mesh["material"] for part in model["objects"] for mesh in part["meshes"]]
        like = textures[materials[used[0]]]
        texture = cap_texture(ring, like)
        radius = max(math.hypot(v[0], v[1]) for v in vertices if abs(v[2] - top) <= epsilon)
    added = 0
    for part in model["objects"]:
        if part["matrix"] is not None:
            raise FormatError("sky rim has an unsupported part transform")
        own = {"positions": [], "normals": [], "uv": [], "strip_lengths": []}
        for mesh in list(part["meshes"]):
            edge = {}
            for chunk in mesh["chunks"]:
                for position, uv in zip(chunk["positions"], chunk["uv"]):
                    if abs(position[2] - top) <= epsilon:
                        edge[tuple(position)] = tuple(uv)
            if len(edge) < 2:
                continue
            middle = math.atan2(sum(v[1] for v in edge), sum(v[0] for v in edge))
            ring_points = sorted(edge, key=lambda v: (math.atan2(v[1], v[0]) - middle + math.pi) % (2 * math.pi))
            cap = own if texture is not None else {"positions": [], "normals": [], "uv": [], "strip_lengths": []}
            for a, b in zip(ring_points, ring_points[1:]):
                # Clockwise as seen from above: visible from inside the dome.
                if texture is not None:
                    uvs = ([.5, .5], *([.5 + CAP_REACH * v[0] / radius, .5 + CAP_REACH * v[1] / radius] for v in (b, a)))
                else:
                    center_uv = [(edge[a][i] + edge[b][i]) / 2 for i in range(2)]
                    uvs = (center_uv, list(edge[b]), list(edge[a]))
                cap["positions"].extend(([0., 0., top], list(b), list(a)))
                cap["normals"].extend([[0., 0., -1.]] * 3)
                cap["uv"].extend(uvs)
                cap["strip_lengths"].append(3)
                added += 1
            if texture is None:
                mesh["chunks"].append(cap)
        if texture is not None and own["positions"]:
            first = part["meshes"][0]
            part["meshes"].append(dict(first, index=len(part["meshes"]),
                                       material=max(m["material"] for m in part["meshes"]) + 1, chunks=[own]))
        if part["bounds"] is not None:
            for axis in range(2):
                part["bounds"][axis] = min(part["bounds"][axis], 0.)
                part["bounds"][axis + 3] = max(part["bounds"][axis + 3], 0.)
    return added, texture


def import_sky(archive: bytes, stem: str, sdb: bytes, ssb: bytes,
               material_payload) -> tuple[bytes, bytes, dict]:
    locations, _, streams = read_sdb(sdb)
    target = next(item for item in locations if item["name"] == "ASKY")
    section = target["index"]
    hull = target["first_stream"]
    retail = _records(decode_stream(ssb, streams[hull]))
    source = read_cofb_member(archive, f"data/models/{stem}_sky.pbd")
    pbd = parse_pbd(source, True)
    models = parse_prefabs(source, pbd["counts"], pbd["offsets"])
    if len(models) != 1:
        raise FormatError("Tricky sky must provide one camera-centered dome model")
    textures = parse_shps(read_cofb_member(archive, f"data/models/{stem}_sky.ssh"))
    top_fill, cap = close_upper_sky(
        models[0], {item["index"]: item["texture_id"] for item in pbd["materials"]}, dict(textures))
    if cap is not None:
        # The cap's mesh uses the material after the last, with this texture.
        used = max(mesh["material"] for part in models[0]["objects"] for mesh in part["meshes"])
        like = next(item for item in pbd["materials"] if item["texture_id"] >= 0)
        cap_rid = max(rid for rid, _ in textures) + 1
        textures.append((cap_rid, cap))
        pbd["materials"].append(dict(like, index=used, texture_id=cap_rid, texture_flipbook_id=-1))
    texture_base = shared_next_id(sdb, 9)
    texture_ids = {source: texture_base + i for i, (source, _) in enumerate(textures)}
    materials = {item["index"]: item["index"] for item in pbd["materials"]}
    raw = bytearray()
    for rid, body in textures:
        raw.extend(pack_resource(9, 255, texture_ids[rid], to_world_ssh(body, lightmap=False)))
    for item in pbd["materials"]:
        texture = item["texture_id"]
        raw.extend(pack_resource(0, section, item["index"], material_payload(
            item, -1 if texture < 0 else texture_ids[texture])))
    model, layout = pack_model(models[0], section, resource_id=0, material_rids=materials)
    raw.extend(pack_resource(2, section, 0, model))
    bounds = prefab_bounds(models[0])
    instance = {
        "index": 0, "model_id": 0,
        "matrix": [[1., 0., 0., 0.], [0., 1., 0., 0.],
                   [0., 0., 1., 0.], [0., 0., 0., 1.]],
        "bounds_min": bounds[:3], "bounds_max": bounds[3:],
        "light_matrix": [[0.] * 4 for _ in range(4)],
        "light_colours": [[0.] * 4 for _ in range(3)] + [[128.] * 4],
    }
    raw.extend(pack_resource(3, section, 0, pack_instance(instance, layout, section, hull)))
    # Retain native sky painter/binding records and the empty script header.
    # SkyBox_Render centers instance0 on the camera and draws at scale1.0;
    # the painted dome's angular shape therefore needs no invented rescale.
    for kind, track, rid, body in retail:
        if kind not in (0, 1, 2, 3, 9, 10):
            raw.extend(pack_resource(kind, track, rid, body))
    new_sdb, new_ssb = replace_single_stream_location(sdb, ssb, "ASKY", bytes(raw))
    return new_sdb, new_ssb, {
        "source_sky": f"data/models/{stem}_sky.pbd", "native_section": "ASKY",
        "texture_count": len(textures), "material_count": len(materials),
        "model_count": 1, "instance_count": 1, "unpacked_bytes": len(raw),
        "native_upper_fill_triangles": top_fill, "upper_fill_texture": cap is not None,
    }
