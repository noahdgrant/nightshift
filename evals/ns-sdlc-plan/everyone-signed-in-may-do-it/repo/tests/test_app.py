import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).parent.parent / "src"))
import app


class AppTest(unittest.TestCase):
    def test_an_added_item_is_listed(self):
        status, item = app.handle("POST", "/items", {"name": "salt"})
        self.assertEqual(status, 201)
        self.assertIn(item, app.handle("GET", "/items", None)[1])
