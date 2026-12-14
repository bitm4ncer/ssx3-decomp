import math
import struct
import unittest

from ssx3_tricky_sky import CAP_REACH, CAP_SIDE, cap_texture, close_upper_sky, rim_colours


def texture(top: tuple[int, int, int], rest: tuple[int, int, int], side: int = 8) -> bytes:
    """An 8-bit Tricky texture: its top three rows in one colour, the rest in another."""
    size = 16 + side * side
    head = bytearray(16)
    head[0] = 2
    head[1:4] = size.to_bytes(3, "little")
    struct.pack_into("<2H", head, 4, side, side)
    palette = bytearray(1024)
    palette[0:4] = bytes(top) + b"\x80"
    palette[4:8] = bytes(rest) + b"\x80"
    clut = bytes.fromhex("21100400000101000001000000000000")
    return bytes(head) + bytes([0] * side * 3 + [1] * side * (side - 3)) + clut + bytes(palette)


def cylinder(segments: int = 8, radius: float = 100., low: float = -50., top: float = 50.) -> dict:
    """An open cylinder, one mesh and one material per segment."""
    meshes = []
    for i in range(segments):
        a0, a1 = (2 * math.pi * (i + k) / segments for k in (0, 1))
        corners = [(a0, low, 0., 1.), (a1, low, 1., 1.), (a0, top, 0., 0.), (a1, top, 1., 0.)]
        meshes.append({"index": i, "material": i, "chunks": [{
            "positions": [[radius * math.cos(a), radius * math.sin(a), z] for a, z, _, _ in corners],
            "normals": [[0., 0., 1.]] * 4, "uv": [[u, v] for _, _, u, v in corners], "strip_lengths": [4]}]})
    return {"scale": [radius, radius, top],
            "objects": [{"matrix": None, "parent": 0xffffffff, "meshes": meshes,
                         "bounds": [-radius, -radius, low, radius, radius, top]}]}


class Cap(unittest.TestCase):
    def setUp(self):
        self.model = cylinder()
        self.materials = {i: i for i in range(8)}
        # West is red, east is blue.
        self.textures = {i: texture((200, 0, 0) if 2 <= i < 6 else (0, 0, 200), (9, 9, 9)) for i in range(8)}

    def test_the_rim_s_colours_are_the_textures_top_rows(self):
        ring = rim_colours(self.model, self.materials, self.textures, 50., 0.01)
        self.assertEqual(len(ring), 360)
        self.assertEqual(tuple(round(v) for v in ring[180]), (200, 0, 0))
        self.assertEqual(tuple(round(v) for v in ring[0]), (0, 0, 200))
        # between them the colours run into each other
        self.assertTrue(0 < ring[90][0] < 200 and 0 < ring[90][2] < 200)

    def test_the_cap_s_texture_runs_from_the_rim_s_colours_to_their_mean(self):
        ring = [(200., 0., 0.)] * 180 + [(0., 0., 200.)] * 180
        body = cap_texture(ring, self.textures[0])
        size = 16 + CAP_SIDE * CAP_SIDE
        self.assertEqual((body[0], int.from_bytes(body[1:4], "little")), (2, size))
        self.assertEqual(len(body), size + 16 + 1024)
        palette = body[size + 16:]

        def colour(x, y):
            i = body[16 + y * CAP_SIDE + x]
            return tuple(palette[4 * i:4 * i + 3])
        middle = colour(CAP_SIDE // 2, CAP_SIDE // 2)
        self.assertTrue(all(abs(a - b) <= 12 for a, b in zip(middle, (100, 0, 100))))
        # +y is 90 degrees: the first half of the ring
        self.assertEqual(colour(CAP_SIDE // 2, CAP_SIDE - 1), (200, 0, 0))
        self.assertEqual(colour(CAP_SIDE // 2, 0), (0, 0, 200))
        self.assertEqual(palette[3], 0x80)

    def test_the_rim_is_closed_by_one_mesh_with_its_own_material(self):
        triangles, cap = close_upper_sky(self.model, self.materials, self.textures)
        self.assertEqual(triangles, 8)
        self.assertIsNotNone(cap)
        meshes = self.model["objects"][0]["meshes"]
        self.assertEqual((len(meshes), meshes[-1]["material"]), (9, 8))
        chunk = meshes[-1]["chunks"][0]
        self.assertEqual(chunk["strip_lengths"], [3] * 8)
        for position, uv in zip(chunk["positions"], chunk["uv"]):
            self.assertEqual(position[2], 50.)
            reach = math.hypot(uv[0] - .5, uv[1] - .5)
            self.assertAlmostEqual(reach, 0. if position[0] == position[1] == 0. else CAP_REACH, places=5)
        # the ring's own meshes are as they were
        self.assertTrue(all(len(mesh["chunks"]) == 1 for mesh in meshes[:8]))
        # a closed sky is left alone
        self.assertEqual(close_upper_sky(self.model, self.materials, self.textures), (0, None))

    def test_without_textures_the_cap_continues_each_mesh_s_top_row(self):
        triangles, cap = close_upper_sky(self.model)
        self.assertEqual((triangles, cap), (8, None))
        meshes = self.model["objects"][0]["meshes"]
        self.assertEqual(len(meshes), 8)
        self.assertTrue(all(len(mesh["chunks"]) == 2 for mesh in meshes))


if __name__ == "__main__":
    unittest.main()
