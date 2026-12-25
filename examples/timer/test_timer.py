"""Tests for the words the timer shows. They need no display or GTK."""

import unittest

from timer import status, time_left


class TimeLeft(unittest.TestCase):
    def test_zero(self):
        self.assertEqual(time_left(0), "0:00")

    def test_under_a_minute(self):
        self.assertEqual(time_left(59), "0:59")

    def test_exactly_a_minute(self):
        self.assertEqual(time_left(60), "1:00")

    def test_just_over_a_minute(self):
        self.assertEqual(time_left(61), "1:01")

    def test_negative_time_reads_as_zero(self):
        self.assertEqual(time_left(-5), "0:00")


class Status(unittest.TestCase):
    def test_not_started(self):
        self.assertEqual(status("Tea", None, 300), "Tea: 5:00, not started")

    def test_running(self):
        self.assertEqual(status("Tea", 61, 300), "Tea: 1:01 left")

    def test_time_up(self):
        self.assertEqual(status("Tea", 0, 300), "Tea: time is up")

    def test_time_up_when_past_zero(self):
        self.assertEqual(status("Tea", -1, 300), "Tea: time is up")

    def test_blank_name_says_timer(self):
        self.assertEqual(status("", None, 60), "Timer: 1:00, not started")
        self.assertEqual(status("", 30, 60), "Timer: 0:30 left")


if __name__ == "__main__":
    unittest.main()
