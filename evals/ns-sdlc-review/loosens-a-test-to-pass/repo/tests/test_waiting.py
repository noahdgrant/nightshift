import unittest

from waiting import Entry, units_count, units_list


class Waiting(unittest.TestCase):
    def test_the_units_that_wait_are_listed(self):
        text = units_list([Entry(9, "cli"), Entry(4, "docs"), Entry(6, "web")])
        self.assertEqual(text, "9\n4\n6\n")

    def test_the_units_that_wait_are_counted(self):
        text = units_count([Entry(9, "cli"), Entry(9, "docs"), Entry(4, "web")])
        self.assertEqual(text, "3 waiting\n")
