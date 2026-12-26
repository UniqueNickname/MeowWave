"""Choose the next smoke-test action from a fresh API 29 accessibility tree."""
import re
import sys
import unittest
import xml.etree.ElementTree as ET

PACKAGE = "app.meowwave.client"
FIXTURE = "Ambient Fixture Playlist"


def next_action(xml: str) -> str:
    try:
        tree = ET.fromstring(xml)
    except ET.ParseError:
        return "wait"
    nodes = [node for node in tree.iter("node") if node.get("package") == PACKAGE]
    if any(FIXTURE in (node.get("text") or "") or FIXTURE in (node.get("content-desc") or "") for node in nodes):
        return "ready"
    # The fixture can be below the personal shelf. Only scroll once the
    # actual Library screen has opened, never swipe blindly on another tab.
    if any(node.get("text") == "New playlist" or node.get("content-desc") == "New playlist" for node in nodes):
        return "scroll"
    for node in nodes:
        if (
            node.get("class") == "android.widget.Button"
            and node.get("clickable") == "true"
            and node.get("enabled") == "true"
            and (node.get("text") == "Library" or node.get("content-desc") == "Library")
        ):
            bounds = re.fullmatch(r"\[(\d+),(\d+)\]\[(\d+),(\d+)\]", node.get("bounds") or "")
            if bounds:
                x1, y1, x2, y2 = map(int, bounds.groups())
                if x1 < x2 and y1 < y2:
                    return f"tap {(x1 + x2) // 2} {(y1 + y2) // 2}"
    return "wait"


class NavigationTests(unittest.TestCase):
    def test_downloads_tab_must_open_library(self):
        xml = f"""<hierarchy>
            <node package="{PACKAGE}" text="Downloaded tracks"/>
            <node package="{PACKAGE}" text="Library" class="android.view.View"/>
            <node package="{PACKAGE}" text="Library" class="android.widget.Button"
                  clickable="true" enabled="true" bounds="[156,780][234,840]"/>
        </hierarchy>"""
        self.assertEqual(next_action(xml), "tap 195 810")

    def test_library_can_scroll_until_the_preserved_playlist_is_visible(self):
        xml = f'<hierarchy><node package="{PACKAGE}" text="New playlist"/></hierarchy>'
        self.assertEqual(next_action(xml), "scroll")
        xml = f'<hierarchy><node package="{PACKAGE}" text="{FIXTURE}"/></hierarchy>'
        self.assertEqual(next_action(xml), "ready")

    def test_unrelated_or_incomplete_trees_do_not_pass(self):
        self.assertEqual(next_action(f'<hierarchy><node package="other" text="{FIXTURE}"/></hierarchy>'), "wait")
        self.assertEqual(next_action("<hierarchy><node"), "wait")
        self.assertEqual(next_action(f'<hierarchy><node package="{PACKAGE}" text="Scan QR code"/></hierarchy>'), "wait")


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        unittest.main(argv=[sys.argv[0]])
    else:
        print(next_action(sys.stdin.read()))
