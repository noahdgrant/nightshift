import unittest

import status
from areas import Unit


class Status(unittest.TestCase):
    def test_the_list_has_a_line_for_each_unit(self):
        ready = [Unit(7, frozenset({"cli"})), Unit(8, frozenset({"docs"}))]
        self.assertEqual(status.ready_list(ready), "7\n8\n")

    def test_a_unit_is_shown_with_its_areas(self):
        ready = Unit(7, frozenset({"web", "cli"}))
        self.assertEqual(status.ready_show(ready), "unit: 7\nareas: cli, web\n")
