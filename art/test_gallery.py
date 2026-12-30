"""Validate the shipped scene independently of Blender and the GPU."""

import ast
import json
import struct
import unittest
from pathlib import Path

import numpy as np
import zstandard
from PIL import Image

ASSETS = Path(__file__).resolve().parents[1] / "assets"
STUDIO = ASSETS / "studio"


def level(name, mip=0):
    data = (STUDIO / f"training-room-{name}.ktx2").read_bytes()
    fmt, _, width, height, _, _, faces, levels = struct.unpack_from("<8I", data, 12)
    if fmt != 97 or faces != 6 or width != height or mip >= levels:
        raise ValueError("Expected a six-face RGBA16F probe")
    offset, length, count = struct.unpack_from("<QQQ", data, 80 + 24 * mip)
    uncompressed = zstandard.ZstdDecompressor().decompress(data[offset : offset + length])
    if len(uncompressed) != count:
        raise ValueError("Incomplete KTX2 level")
    size = width >> mip
    return np.frombuffer(uncompressed, dtype="<f2").reshape(6, size, size, 4)[..., :3].astype(np.float32)


class GalleryTests(unittest.TestCase):
    def test_cabinet_clears_all_six_drop_pockets(self):
        # A support used to be visible inside the leather from directly
        # above. Test the exported Y-up cabinet, including its bevels.
        glb = (ASSETS / "models/q8-cabinet.glb").read_bytes()
        length = struct.unpack_from("<I", glb, 12)[0]
        doc = json.loads(glb[20 : 20 + length])

        def accessor(index):
            attr = doc["accessors"][index]
            view = doc["bufferViews"][attr["bufferView"]]
            fmt = {5126: "<f4", 5125: "<u4", 5123: "<u2"}[attr["componentType"]]
            return np.frombuffer(
                glb,
                dtype=fmt,
                count=attr["count"] * (3 if attr["type"] == "VEC3" else 1),
                offset=28 + length + view.get("byteOffset", 0) + attr.get("byteOffset", 0),
            )

        # Conservative clearance boxes in the exported cabinet. The falling
        # centre must clear the underside of the trim and the shoe on each
        # leg, including a ball radius on both sides of the brass outlet.
        for mesh in doc["meshes"]:
            for part in mesh["primitives"]:
                xyz = accessor(part["attributes"]["POSITION"]).reshape(-1, 3)
                tris = xyz[accessor(part["indices"])].reshape(-1, 3, 3)
                lo, hi = tris.min(axis=1), tris.max(axis=1)
                for side in (-1, 1):
                    for end in (-1, 0, 1):
                        if end:
                            bounds = (
                                (end * 1.226, 0.637, side * 0.592),
                                (end * 1.300, 0.799, side * 0.655),
                            )
                        else:
                            bounds = ((-0.039, 0.637, side * 0.645), (0.039, 0.799, side * 0.722))
                        x = end * 1.3035
                        z = 0.6685 if end else 0.7030
                        outlet = (
                            (x - 0.029, 0.527, side * (z - 0.029)),
                            (x + 0.029, 0.662, side * 0.775),
                        )
                        # Both middle returns go towards -X. Corner returns
                        # curve inwards from their respective ends.
                        direction = 1 if end == -1 else -1
                        track = (
                            (x - direction * 0.029, 0.490, side * 0.774),
                            (x + direction * 0.430, 0.596, side * 0.834),
                        )
                        for region in (bounds, outlet, track):
                            corner, opposite = np.sort(region, axis=0)
                            overlaps = np.all((hi > corner) & (lo < opposite), axis=1)
                            self.assertFalse(np.any(overlaps), (mesh["name"], end, side, region))

    def test_duya_supplies_only_the_cabinet_and_fitted_trim(self):
        models = ASSETS / "models"
        glb = (models / "duya-trim.glb").read_bytes()
        magic, version, length, json_length = struct.unpack_from("<4sIII", glb)
        self.assertEqual((magic, version, length), (b"glTF", 2, len(glb)))
        doc = json.loads(glb[20 : 20 + json_length])
        root = doc["nodes"][doc["scenes"][0]["nodes"][0]]
        self.assertEqual(root["extras"]["reference_m"], [2.54, 0.812, 1.27])
        self.assertEqual(root["extras"]["corner_mouth_m"], 0.084)
        self.assertEqual(root["extras"]["side_mouth_m"], 0.087)
        self.assertCountEqual([mesh["name"] for mesh in doc["meshes"]], ["Cabinet", "Fixed trim"])
        self.assertTrue(all("bufferView" in img for img in doc["images"]))

        # The GT7 pass draws one non-indexed rail mesh alongside the bed and noses.
        rails = []
        for mesh in doc["meshes"]:
            for part in mesh["primitives"]:
                material = doc["materials"][part["material"]]
                if material["name"].startswith("DY | 18 | "):
                    rails.append(part)
                if "occlusionTexture" in material:
                    self.assertEqual(material["occlusionTexture"]["texCoord"], 1)
                    self.assertIn("TEXCOORD_1", part["attributes"])
        self.assertEqual(len(rails), 1)
        self.assertNotIn("indices", rails[0])
        self.assertIn("occlusionTexture", doc["materials"][rails[0]["material"]])
        with Image.open(models / "duya-rug.png") as rug, Image.open(STUDIO / "gallery-light.png") as room:
            self.assertEqual((rug.size, rug.mode), (room.size, room.mode))
        with Image.open(models / "duya-preview.png") as card:
            self.assertEqual(card.width * 9, card.height * 16)

    def test_canopy_configuration_is_shared_and_symmetric(self):
        height, radiance, strips = ast.literal_eval((STUDIO / "canopy.ron").read_text())
        self.assertGreater(height, 2.0)
        self.assertGreater(min(radiance), 0.0)
        self.assertEqual(len(strips), 7)
        self.assertEqual(sum(w > d for x, z, w, d in strips), 2)
        for x, z, w, d in strips:
            self.assertIn((-x, -z, w, d), strips)
            self.assertGreater(min(w, d), 0.0)

    def test_actual_bake_has_two_uv_sets_and_valid_atlas_coordinates(self):
        glb = (STUDIO / "gallery.glb").read_bytes()
        magic, version, length, json_length = struct.unpack_from("<4sIII", glb)
        self.assertEqual((magic, version, length), (b"glTF", 2, len(glb)))
        doc = json.loads(glb[20 : 20 + json_length])
        attrs = set()
        for mesh in doc["meshes"]:
            for part in mesh["primitives"]:
                key = doc["materials"][part["material"]]["name"]
                self.assertTrue(key.startswith("Club_"))
                attrs.add(key[5:])
                fields = part["attributes"]
                self.assertTrue({"NORMAL", "TANGENT", "TEXCOORD_0", "TEXCOORD_1"} <= fields.keys())
                tex = doc["accessors"][fields["TEXCOORD_1"]]
                self.assertEqual(tex["componentType"], 5126)
                view = doc["bufferViews"][tex["bufferView"]]
                offset = 28 + json_length + view.get("byteOffset", 0) + tex.get("byteOffset", 0)
                uv = np.ndarray(
                    (tex["count"], 2),
                    dtype="<f4",
                    buffer=glb,
                    offset=offset,
                    strides=(view.get("byteStride", 8), 4),
                )
                self.assertTrue(np.all((uv > 0) & (uv < 1)), key)
        self.assertTrue({"wall", "floor", "rug", "glass", "print", "seat", "maple", "slat"} <= attrs)
        with Image.open(STUDIO / "gallery-light.png") as image:
            self.assertEqual((image.size, image.mode), ((2048, 2048), "RGB"))
            counts = np.asarray(image)
            self.assertGreater(np.quantile(counts, 0.99), 100)
            self.assertLess(np.mean(counts == 255), 0.01)

    def test_irradiance_faces_the_window_and_specular_has_no_second_canopy(self):
        # Cubemap face 4 samples world -Z, face 5 samples the picture wall.
        diffuse = level("diffuse")
        self.assertEqual(diffuse.shape, (6, 32, 32, 3))
        self.assertGreater(diffuse[4, 16, 16].mean(), 2 * diffuse[5, 16, 16].mean())
        specular = level("specular")
        self.assertEqual(specular.shape, (6, 512, 512, 3))
        self.assertGreater(np.quantile(specular[4], 0.95), 150)
        self.assertLess(specular[2, 172:340, 172:340].max(), 100)
        for layer in [diffuse, specular, *(level("specular", m) for m in range(1, 10))]:
            self.assertTrue(np.isfinite(layer).all())
            self.assertGreaterEqual(layer.min(), 0.0)
        self.assertLess(level("specular", 7).max(), specular.max())


if __name__ == "__main__":
    unittest.main()
