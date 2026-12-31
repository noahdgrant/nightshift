import unittest

from src import app


class App(unittest.TestCase):
    def test_has_a_handler(self):
        self.assertTrue(hasattr(app.Handler, "do_GET"))
