import struct
import unittest

from tricky_ssh import _psmt8_palette
from tricky_ui_assets import card_rgba


def card(palette: bytes, flags: int = 0) -> bytes:
    """A 256x256 indexed card whose texel (x, y) is index x."""
    texels = bytes(range(256)) * 256
    size = 16 + len(texels)
    head = bytes([2]) + size.to_bytes(3, "little") + struct.pack("<2H", 256, 256) + bytes(8)
    return head + texels + bytes(12) + struct.pack("<I", flags) + palette


class CardRgba(unittest.TestCase):
    def setUp(self):
        # Colour i is (i, 255 - i, 0), alpha 0x80: every index is told apart.
        self.palette = b"".join(bytes((i, 255 - i, 0, 0x80)) for i in range(256))

    def test_each_texel_gets_the_colour_at_its_index(self):
        rgba = card_rgba(card(self.palette))
        for index in (0, 7, 8, 16, 24, 255):
            self.assertEqual(rgba[index * 4:index * 4 + 4], bytes((index, 255 - index, 0, 255)))

    def test_a_palette_stored_in_gs_order_is_put_back(self):
        rgba = card_rgba(card(_psmt8_palette(self.palette), flags=0x2000))
        for index in (8, 16, 24):
            self.assertEqual(rgba[index * 4:index * 4 + 4], bytes((index, 255 - index, 0, 255)))


if __name__ == "__main__":
    unittest.main()
