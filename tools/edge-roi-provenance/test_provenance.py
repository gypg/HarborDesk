from dataclasses import replace
import json
import unittest

from provenance import Geometry, MAX_PIXELS, Rect, TargetError, check_geometry, compare_owned, sample_own_paint


class Model:
    def __init__(self):
        self.geometry = Geometry(Rect(-115, -90, 125, 100), Rect(0, 0, 200, 150),
                                 Rect(-100, -60, 100, 90), 144, "explicit_full_region")
        self.holes, self.foreign = set(), set()
        self.point_calls, self.snapshot_calls = [], 0
        self.cover_calls = 0

    def snapshot(self):
        self.snapshot_calls += 1
        return self.geometry

    def region_covers(self, geometry, screen):
        self.cover_calls += 1
        # This is window-local, including nonclient offsets.
        return not any((x + geometry.window.left, y + geometry.window.top) in
                       {(sx, sy) for sy in range(screen.top, screen.bottom) for sx in range(screen.left, screen.right)}
                       for x, y in self.holes)

    def point_is_target(self, x, y):
        self.point_calls.append((x, y))
        return (x, y) not in self.foreign


class GeometryTests(unittest.TestCase):
    def setUp(self):
        self.model, self.roi = Model(), Rect(10, 10, 20, 20)

    def test_negative_origin_and_real_nonclient_offset(self):
        r = check_geometry(self.model, self.roi)
        self.assertEqual(r["screen_roi"], [-90, -50, -80, -40])
        self.assertEqual(r["points_checked"], 100)
        self.assertTrue(r["geometry_verified_at_checks"])
        self.assertEqual(r["composition_provenance"], "not_tested")

    def test_half_open_client_last_pixel_inside(self):
        self.assertTrue(check_geometry(self.model, Rect(199, 149, 200, 150))["geometry_verified_at_checks"])
        self.assertEqual(check_geometry(self.model, Rect(199, 149, 201, 150))["reason"], "outside_client")

    def test_half_open_region_hole_right_boundary(self):
        self.model.holes.add((35, 40))  # screen (-80,-50): exactly outside right
        self.assertTrue(check_geometry(self.model, self.roi)["geometry_verified_at_checks"])
        self.model.holes = {(34, 40)}  # screen (-81,-50): last pixel inside
        self.assertEqual(check_geometry(self.model, self.roi)["reason"], "window_region_excludes_roi")

    def test_one_pixel_hole_not_detectable_from_four_corners(self):
        self.model.holes.add((30, 45))  # screen (-85,-45)
        corners = [(-90, -50), (-81, -50), (-90, -41), (-81, -41)]
        self.assertTrue(all(self.model.point_is_target(*p) for p in corners))
        self.model.point_calls.clear()
        r = check_geometry(self.model, self.roi)
        self.assertEqual(r["reason"], "window_region_excludes_roi")
        self.assertEqual(self.model.point_calls, [])

    def test_non_target_hit_is_boolean_and_stops_all_queries(self):
        self.model.foreign.add((-89, -50))
        r = check_geometry(self.model, self.roi)
        self.assertTrue(r["non_target_hit"])
        self.assertEqual(r["points_checked"], 2)
        self.assertEqual(self.model.snapshot_calls, 1)
        self.assertEqual(self.model.point_calls, [(-90, -50), (-89, -50)])
        self.assertNotIn("hwnd", json.dumps(r).lower())

    def test_foreign_at_last_pixel_does_not_pass(self):
        self.model.foreign.add((-81, -41))
        r = check_geometry(self.model, self.roi)
        self.assertEqual(r["reason"], "non_target_hit")
        self.assertEqual(r["points_checked"], 100)

    def test_no_render_after_non_target(self):
        self.model.foreign.add((-90, -50))
        def forbidden(_):
            self.fail("must stop before any pixel source")
        r = sample_own_paint(self.model, self.roi, forbidden)
        self.assertFalse(r["usable"])
        self.assertIsNone(r["sha256"])

    def test_stale_fixed_roi_rejected_before_point_queries(self):
        r = check_geometry(self.model, self.roi, expected_screen=Rect(-91, -50, -81, -40))
        self.assertEqual(r["reason"], "screen_roi_mismatch")
        self.assertEqual(self.model.point_calls, [])

    def test_one_pixel_move_during_check(self):
        def move():
            g = self.model.geometry
            self.model.geometry = replace(g, window=g.window.offset(1, 0), client_screen=g.client_screen.offset(1, 0))
        r = check_geometry(self.model, self.roi, _checkpoint=move)
        self.assertEqual(r["reason"], "geometry_changed_during_check")

    def test_region_change_without_move_invalidates_sample(self):
        def reshape():
            self.model.geometry = replace(self.model.geometry, region_sha256="different_explicit_region")
        r = sample_own_paint(self.model, self.roi, lambda _: b"\0" * 400, _checkpoint=reshape)
        self.assertFalse(r["usable"])
        self.assertIsNone(r["sha256"])

    def test_dpi_change_without_move_invalidates_check(self):
        r = check_geometry(self.model, self.roi, _checkpoint=lambda: setattr(
            self.model, "geometry", replace(self.model.geometry, dpi=192)))
        self.assertEqual(r["reason"], "geometry_changed_during_check")

    def test_unknown_region_does_not_assume_rectangle(self):
        self.model.geometry = replace(self.model.geometry, region_sha256="")
        self.assertEqual(check_geometry(self.model, self.roi)["reason"], "region_unknown_or_absent")
        self.assertEqual(self.model.point_calls, [])

    def test_hidden_target_rejected(self):
        self.model.geometry = replace(self.model.geometry, visible=False)
        self.assertEqual(check_geometry(self.model, self.roi)["reason"], "target_not_visible")

    def test_unexpected_coordinate_virtualization_rejected(self):
        self.model.geometry = replace(self.model.geometry, client_screen=Rect(-100, -60, 50, 90))
        self.assertEqual(check_geometry(self.model, self.roi)["reason"], "nonphysical_coordinate_mapping")

    def test_invalid_or_excessive_roi_performs_no_queries(self):
        for roi in (Rect(1, 1, 1, 2), Rect(2, 1, 1, 2), Rect(0, 0, MAX_PIXELS + 1, 1)):
            self.assertEqual(check_geometry(self.model, roi)["reason"], "invalid_roi")
        self.assertEqual(self.model.snapshot_calls, 0)

    def test_rectangle_rejects_bool_float_and_coordinate_overflow(self):
        for value in (True, 1.0, 2**30, -(2**30) - 1):
            with self.assertRaises(ValueError):
                Rect(value, 0, 20, 20)

    def test_identity_or_query_error_is_closed_failure(self):
        def exited():
            raise TargetError("owned_process_exited")
        self.model.snapshot = exited
        r = check_geometry(self.model, self.roi)
        self.assertEqual(r["reason"], "owned_process_exited")
        self.assertFalse(r["geometry_verified_at_checks"])

    def test_owned_bitmap_wrong_size_is_failure(self):
        with self.assertRaisesRegex(ValueError, "owned_paint_size_mismatch"):
            sample_own_paint(self.model, self.roi, lambda _: b"")

    def test_static_vs_local_animation_never_claims_composition(self):
        a = sample_own_paint(self.model, self.roi, lambda _: b"\0" * 400)
        b = sample_own_paint(self.model, self.roi, lambda _: b"\1" * 4 + b"\0" * 396)
        self.assertEqual(compare_owned([a, a])["changes"], 0)
        result = compare_owned([a, b])
        self.assertEqual(result["changes"], 1)
        self.assertEqual(result["composition_provenance"], "not_tested")

    def test_failed_missing_or_foreign_source_not_summarized(self):
        a = sample_own_paint(self.model, self.roi, lambda _: b"\0" * 400)
        for rows in ([], [a], [a, dict(a, usable=False)], [a, dict(a, source="desktop")]):
            with self.assertRaises(ValueError):
                compare_owned(rows)


if __name__ == "__main__":
    unittest.main()
