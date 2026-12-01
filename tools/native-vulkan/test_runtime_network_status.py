#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import unittest
from unittest.mock import patch
import runtime_network_status as network

class NetworkStatusTests(unittest.TestCase):
    def test_loopback_only(self):
        r=network.classify([(1,network.IFF_UP|network.IFF_LOOPBACK|network.IFF_RUNNING)])
        self.assertEqual(r["link_state"],"no_active_non_loopback")
        self.assertEqual(r["non_loopback_interfaces"],0)
        self.assertEqual(r["internet_reachability"],"unknown")

    def test_down_and_unready_links(self):
        r=network.classify([(1,0),(2,network.IFF_UP),(3,network.IFF_RUNNING)])
        self.assertEqual(r["active_non_loopback_interfaces"],0)
        self.assertEqual(r["non_loopback_interfaces"],3)

    def test_active_link_not_internet_or_identity(self):
        r=network.classify([(2,network.IFF_UP|network.IFF_RUNNING)])
        self.assertEqual(r["link_state"],"active_link_present")
        self.assertEqual(r["internet_reachability"],"unknown")
        self.assertFalse(r["authenticated_user_verified"])
        self.assertFalse(r["entitlements_verified"])

    def test_query_failure_is_unknown_not_offline(self):
        with patch.object(network,"interface_flags",side_effect=OSError("interface disappeared")):
            r=network.snapshot()
        self.assertFalse(r["inspection_complete"])
        self.assertEqual(r["link_state"],"unknown")
        self.assertIsNone(r["active_non_loopback_interfaces"])

    def test_real_linux_snapshot(self):
        r=network.snapshot()
        self.assertTrue(r["inspection_complete"])
        self.assertIn(r["link_state"],("no_active_non_loopback","active_link_present"))
        self.assertFalse(r["authenticated_user_verified"])
        self.assertFalse(r["entitlements_verified"])

if __name__=="__main__":
    unittest.main()
