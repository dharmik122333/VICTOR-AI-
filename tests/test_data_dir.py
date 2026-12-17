"""~/.freefall holds the brain's control socket, so it must stay private (0700)."""

import ntpath
import sys

import pytest

from freefall import winacl
from freefall.server import socket_path
from freefall.tasks import TaskStore


def mode(path):
    return path.stat().st_mode & 0o777


@pytest.fixture
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("USERPROFILE", str(tmp_path))
    return tmp_path


def test_task_store_creates_a_private_data_dir(home):
    TaskStore(home / ".freefall" / "tasks.sqlite").close()
    if sys.platform == "win32":
        assert winacl.check_private(home / ".freefall") == (True, False, False)
    else:
        assert mode(home / ".freefall") == 0o700


def test_cli_then_brain_works_on_a_fresh_home(home):
    # Check Windows home resolution even on POSIX runners.
    assert ntpath.expanduser("~") == str(home)
    TaskStore(home / ".freefall" / "tasks.sqlite").close()
    endpoint = "control-8765.json" if sys.platform == "win32" else "control-8765.sock"
    assert socket_path(8765) == home / ".freefall" / endpoint


def test_brain_tightens_a_dir_others_could_only_read(home):
    d = home / ".freefall"
    if sys.platform == "win32":
        d.mkdir()
        winacl.restrict_owner_only(d, is_dir=True)
        winacl.grant_sid_access(d, winacl.SID_EVERYONE, winacl.FILE_GENERIC_READ)
        assert winacl.check_private(d) == (True, True, False)
        socket_path(8765)
        assert winacl.check_private(d) == (True, False, False)
    else:
        d.mkdir(mode=0o755)
        d.chmod(0o755)
        socket_path(8765)
        assert mode(d) == 0o700


@pytest.mark.parametrize("unsafe", [0o775, 0o777, 0o757])
def test_brain_still_refuses_a_dir_others_could_write(home, unsafe):
    d = home / ".freefall"
    if sys.platform == "win32":
        d.mkdir()
        winacl.restrict_owner_only(d, is_dir=True)
        winacl.grant_sid_access(d, winacl.SID_EVERYONE, winacl.FILE_GENERIC_WRITE)
        with pytest.raises(PermissionError):
            socket_path(8765)
        assert winacl.check_private(d)[2] is True
    else:
        d.mkdir()
        d.chmod(unsafe)
        with pytest.raises(PermissionError):
            socket_path(8765)
        assert mode(d) == unsafe
