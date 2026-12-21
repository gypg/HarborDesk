"""Deterministic tests; imports never enumerate, activate or play a device."""
import ctypes as c
import json
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch
import uuid

from policy import Endpoint, Failure, Pending, expected_bands, preflight, raster_levels, response_matches
from win_audio import Wave, mix_format, tone_packet
from spectrum_device_qa import discovery, parser, run


def image(levels, width=240, height=80):
    colors = [0xFAFAFA, 0xA04210, 0x141414]
    def bgr(color):
        return bytes([(color >> 16) & 255, (color >> 8) & 255, color & 255, 0])
    data = bytearray(bgr(colors[0]) * (width * height))
    bottom, available = height - 4, height - 12
    for x in range(width):
        at = (bottom * width + x) * 4
        data[at:at + 4] = bgr(colors[2])
    for i, value in enumerate(levels):
        x0, x1 = width * i // 24 + 1, max(width * (i + 1) // 24 - 1, width * i // 24 + 2)
        for y in range(bottom - int(value * available), bottom):
            for x in range(x0, x1):
                at = (y * width + x) * 4
                data[at:at + 4] = bgr(colors[1])
    return width, height, data, *colors


class PreflightTests(unittest.TestCase):
    def test_no_selection_never_chooses_current_default(self):
        with self.assertRaisesRegex(Pending, "not_explicitly_selected"):
            preflight([Endpoint("ordinary", 1)], "ordinary")
    def test_confirmation_required_even_for_exact_default(self):
        with self.assertRaisesRegex(Pending, "confirmation_required"):
            preflight([Endpoint("test", 1)], "test", "test")
    def test_mismatched_default_rejected(self):
        with self.assertRaisesRegex(Pending, "not_default"):
            preflight([Endpoint("test", 1), Endpoint("ordinary", 1)], "ordinary", "test", True)
    def test_missing_or_capture_id_rejected(self):
        with self.assertRaisesRegex(Pending, "not_a_present_render"):
            preflight([], None, "capture-only", True)
    def test_disabled_unplugged_and_not_present_rejected(self):
        for state in [0, 2, 4, 8, 9]:
            with self.subTest(state=state), self.assertRaisesRegex(Pending, "not_active"):
                preflight([Endpoint("test", state)], "test", "test", True)
    def test_no_default_rejected(self):
        with self.assertRaises(Pending):
            preflight([Endpoint("test", 1)], None, "test", True)
    def test_unique_active_explicit_default_passes(self):
        result = preflight([Endpoint("test", 1)], "test", "test", True)
        self.assertEqual(len(result), 64)
        self.assertNotIn("test", result)
    def test_malformed_selection_rejected(self):
        for selected in ["", "x\0y", "x" * 2049]:
            with self.assertRaises(Failure): preflight([], None, selected, True)
    def test_inventory_contains_no_raw_id_or_device_names(self):
        class ReadOnly:
            def endpoints(self): return [Endpoint("private-id", 1)]
            def default(self): return "private-id"
        _, _, result = discovery(ReadOnly())
        self.assertNotIn("private-id", json.dumps(result))
        self.assertEqual(result["client_activations"], 0)


class SignalTests(unittest.TestCase):
    def test_common_sample_rates_have_distinct_low_high_targets(self):
        for rate in [8000, 16000, 32000, 44100, 48000, 96000, 192000]:
            with self.subTest(rate=rate):
                low, high = expected_bands(rate, (375, 3000))
                self.assertTrue(0 <= low < high < 24)
    def test_fixed_48k_default_plan(self):
        self.assertEqual(expected_bands(48000, (375, 3000)), [8, 17])
    def test_raw_image_recovers_bar_heights_and_silence(self):
        original = [i / 24 for i in range(24)]
        actual = raster_levels(*image(original))
        self.assertTrue(all(abs(a - b) < .02 for a, b in zip(actual, original)))
        self.assertEqual(raster_levels(*image([0.] * 24)), [0.] * 24)
    def test_dark_pulse_32_column_image_recovers_24_bands(self):
        width, height = 640, 240
        base = 0x201A18
        def bgr(color):
            return bytes([(color >> 16) & 255, (color >> 8) & 255, color & 255, 0])
        data = bytearray(bgr(base) * (width * height))
        inset = max(width // 35, 6)
        pitch = (width - 2 * inset) / 32.0
        baseline = height * 7 // 10
        bar = max(1, round(pitch * 0.78))
        row_gap = max(1, bar // 5)
        max_rise = baseline - 6
        levels24 = [0.0] * 24
        levels24[8] = 0.85
        levels24[17] = 0.75
        for idx in range(32):
            pos = idx * 23.0 / 31.0
            lo = int(pos)
            hi = min(23, lo + 1)
            frac = pos - lo
            lvl = levels24[lo] * (1.0 - frac) + levels24[hi] * frac
            cx = inset + round((idx + 0.5) * pitch)
            left = cx - bar // 2
            right = left + bar
            color = 0x9054FF
            for x in range(left, right):
                at = ((baseline - 1) * width + x) * 4
                data[at:at + 4] = bgr(color)
            rise = round(max_rise * lvl)
            dist = 0
            while dist < rise:
                bottom = baseline - 1 - row_gap - dist
                top = max(0, bottom - min(bar, rise - dist))
                for y in range(top, bottom):
                    for x in range(left, right):
                        at = (y * width + x) * 4
                        data[at:at + 4] = bgr(color)
                dist += bar + row_gap
        recovered = raster_levels(width, height, bytes(data), 0xFFFFFF, 0x0078D7, 0x000000)
        self.assertEqual(len(recovered), 24)
        self.assertEqual(response_matches(recovered, 48000, (375, 3000)), [8, 17])
    def test_blank_capture_cannot_be_mistaken_for_silence(self):
        params = list(image([0.] * 24)); params[2] = bytes(len(params[2]))
        with self.assertRaisesRegex(Failure, "no_baseline"):
            raster_levels(*params)
    def test_truncated_raster_rejected(self):
        params = list(image([0.] * 24)); params[2] = params[2][:-1]
        with self.assertRaises(Failure): raster_levels(*params)
    def test_single_tone_wrong_peak_rejected(self):
        levels = [.1] * 24; levels[8], levels[22] = .5, .9
        with self.assertRaisesRegex(Failure, "wrong_band"):
            response_matches(levels, 48000, (375,))
    def test_multi_tone_requires_each_band(self):
        levels = [0.] * 24; levels[8] = .8
        with self.assertRaisesRegex(Failure, "band_missing"):
            response_matches(levels, 48000, (375, 3000))
        levels[17] = .8
        self.assertEqual(response_matches(levels, 48000, (375, 3000)), [8, 17])
    def test_nonfinite_and_out_of_range_levels_rejected(self):
        for value in [float("nan"), float("inf"), -1, 2]:
            with self.assertRaises(Failure): response_matches([value] * 24, 48000, (375,))


class FormatTests(unittest.TestCase):
    def wave(self, bits=32, tag=3, channels=2, rate=48000):
        return struct.pack("<HHIIHHH", tag, channels, rate, rate * channels * (bits // 8), channels * (bits // 8), bits, 0)
    def test_packed_windows_waveformat_layout(self):
        self.assertEqual(c.sizeof(Wave), 18)
    def test_float_and_pcm_formats(self):
        self.assertEqual(mix_format(self.wave())["rate"], 48000)
        for bits in (16, 24, 32):
            self.assertEqual(mix_format(self.wave(bits, 1))["bits"], bits)
    def test_extensible_format(self):
        head = bytearray(self.wave()); struct.pack_into("<H", head, 0, 0xfffe); struct.pack_into("<H", head, 16, 22)
        data = head + struct.pack("<HI", 32, 3) + uuid.UUID("00000003-0000-0010-8000-00aa00389b71").bytes_le
        self.assertEqual(mix_format(data)["tag"], 3)
    def test_invalid_formats_rejected(self):
        for data in [b"", self.wave(8, 1), self.wave(32, 3, 0), self.wave(32, 3, 9), self.wave(32, 3, 2, 384000)]:
            with self.assertRaises(Failure): mix_format(data)
    def test_generated_silence_and_boundaries(self):
        f = mix_format(self.wave())
        self.assertEqual(tone_packet(f, 0, 100, ()), bytes(800))
        data = tone_packet(f, 0, 4096, (375, 3000))
        values = struct.unpack("<8192f", data)
        self.assertLessEqual(max(map(abs, values)), .240001)
        self.assertEqual(values[0::2], values[1::2])
        with self.assertRaises(Failure): tone_packet(f, 0, 4097, (375,))
    def test_multitone_pcm_encodings_are_bounded(self):
        for bits in (16, 24, 32):
            f = mix_format(self.wave(bits, 1))
            packet = tone_packet(f, 7, 32, (375, 3000))
            self.assertEqual(len(packet), 32 * f["stride"])
    def test_pcm24_in_32_keeps_unused_low_bits_zero(self):
        f = mix_format(self.wave(32, 1)); f["valid_bits"] = 24
        packet = tone_packet(f, 7, 32, (375,))
        self.assertTrue(all(v & 255 == 0 for v in struct.unpack("<64i", packet)))


class CliTests(unittest.TestCase):
    def test_native_wait_retries_only_unready_raster(self):
        from win_panel import Panel
        from unittest.mock import Mock
        panel = object.__new__(Panel); panel.guard = Mock()
        condition = Mock(side_effect=[Pending("private_graph_readback_not_observable"), True])
        with patch("win_panel.time.sleep"):
            panel.wait(condition, "unready")
        self.assertEqual(condition.call_count, 2)
        with self.assertRaisesRegex(Pending, "unrelated_pending"):
            panel.wait(Mock(side_effect=Pending("unrelated_pending")), "unready")
    def test_fresh_empty_desktop_is_not_an_enumeration_failure(self):
        from win_panel import Panel
        panel = object.__new__(Panel)
        class N:
            def EnumDesktopWindows(self, *args): c.set_last_error(0); return 0
        panel.native, panel.desktop = N(), 1
        self.assertFalse(panel.ready())
    def test_desktop_enumeration_access_error_is_fatal(self):
        from win_panel import Panel
        panel = object.__new__(Panel)
        class N:
            def EnumDesktopWindows(self, *args): c.set_last_error(5); return 0
        panel.native, panel.desktop = N(), 1
        with self.assertRaisesRegex(Failure, "failed:5"): panel.ready()
    def test_preflight_pending_does_not_open_renderer_or_launch_product(self):
        class ReadOnly:
            def __enter__(self): return self
            def __exit__(self, *a): pass
            def endpoints(self): return [Endpoint("ordinary", 1)]
            def default(self): return "ordinary"
        with tempfile.TemporaryDirectory() as root, patch("win_audio.Audio", ReadOnly), patch("win_audio.Renderer") as renderer, patch("spectrum_device_qa.exercise_device") as product:
            options = parser().parse_args(["preflight", "--report-dir", root, "--endpoint-id", "missing", "--dedicated-test-endpoint"])
            self.assertEqual(run(options), 2)
            renderer.assert_not_called(); product.assert_not_called()
            report = next(Path(root).glob("run-*/result.json")).read_text(encoding="utf-8")
            self.assertNotIn('"ordinary"', report)
            self.assertIn("pending", report)
    def test_discovery_does_not_have_client_or_source_methods(self):
        from win_audio import Audio
        self.assertFalse(hasattr(Audio, "set_default"))
        self.assertFalse(hasattr(Audio, "capture"))
    def test_device_gate_rejects_before_product_or_renderer_construction(self):
        from spectrum_device_qa import exercise_device
        class ReadOnly:
            def endpoints(self): return [Endpoint("test", 1), Endpoint("ordinary", 1)]
            def default(self): return "ordinary"
        with patch("win_panel.Panel") as panel, patch("win_audio.Renderer") as renderer:
            with self.assertRaisesRegex(Pending, "not_default"):
                exercise_device(ReadOnly(), "test", Path("unused"), [], Path("unused"))
            panel.assert_not_called(); renderer.assert_not_called()


if __name__ == "__main__":
    unittest.main()
