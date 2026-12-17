"""Windows NTFS ownership and DACL privacy checks (no external dependencies).

POSIX enforces owner-only permissions with `st_uid` and `0700`/`0600` mode bits.
On Windows those mode bits do not isolate users on NTFS; DACLs do. This module
uses advapi32/kernel32 via `ctypes` to:

- create or tighten private folders and files (`~/.freefall`, `runs/`, locks,
  `chatgpt-workdir`, `control-<port>.json`) so only the current user holds access;
- verify whether an existing directory is private, tightenable, or writable by
  other users;
- verify trusted ownership/write-protection for executables (`chatgpt:` Codex CLI).
"""

from __future__ import annotations

import ctypes
import sys
from ctypes import wintypes
from pathlib import Path

SE_FILE_OBJECT = 1
OWNER_SECURITY_INFORMATION = 0x00000001
DACL_SECURITY_INFORMATION = 0x00000004
PROTECTED_DACL_SECURITY_INFORMATION = 0x80000000

TOKEN_QUERY = 0x0008
TOKEN_USER_INFO_CLASS = 1

ACL_SIZE_INFORMATION_CLASS = 2
ACCESS_ALLOWED_ACE_TYPE = 0
ACCESS_DENIED_ACE_TYPE = 1
INHERIT_ONLY_ACE = 0x08

GRANT_ACCESS = 1
SET_ACCESS = 2
TRUSTEE_IS_SID = 0
TRUSTEE_IS_UNKNOWN = 0

NO_INHERITANCE = 0x0
OBJECT_INHERIT_ACE = 0x1
CONTAINER_INHERIT_ACE = 0x2

FILE_READ_DATA = 0x00000001
FILE_WRITE_DATA = 0x00000002
FILE_APPEND_DATA = 0x00000004
FILE_WRITE_EA = 0x00000010
FILE_WRITE_ATTRIBUTES = 0x00000100
DELETE = 0x00010000
WRITE_DAC = 0x00040000
WRITE_OWNER = 0x00080000
SYNCHRONIZE = 0x00100000
READ_CONTROL = 0x00020000
GENERIC_ALL = 0x10000000
GENERIC_WRITE = 0x40000000
GENERIC_READ = 0x80000000

FILE_ALL_ACCESS = 0x001F01FF
FILE_GENERIC_READ = 0x00120089
FILE_GENERIC_WRITE = 0x00120116

WRITE_MASK = (
    FILE_WRITE_DATA
    | FILE_APPEND_DATA
    | FILE_WRITE_EA
    | FILE_WRITE_ATTRIBUTES
    | DELETE
    | WRITE_DAC
    | WRITE_OWNER
    | GENERIC_WRITE
    | GENERIC_ALL
)
READ_MASK = FILE_READ_DATA | GENERIC_READ | GENERIC_ALL

SID_SYSTEM = "S-1-5-18"
SID_ADMINS = "S-1-5-32-544"
SID_OWNER_RIGHTS = "S-1-3-4"
SID_EVERYONE = "S-1-1-0"


def is_available() -> bool:
    return sys.platform == "win32"


if sys.platform == "win32":
    _kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    _advapi32 = ctypes.WinDLL("advapi32", use_last_error=True)

    class _SID_AND_ATTRIBUTES(ctypes.Structure):
        _fields_ = [("Sid", ctypes.c_void_p), ("Attributes", wintypes.DWORD)]

    class _TOKEN_USER(ctypes.Structure):
        _fields_ = [("User", _SID_AND_ATTRIBUTES)]

    class _ACL_SIZE_INFORMATION(ctypes.Structure):
        _fields_ = [
            ("AceCount", wintypes.DWORD),
            ("AclBytesInUse", wintypes.DWORD),
            ("AclBytesFree", wintypes.DWORD),
        ]

    class _TRUSTEE_W(ctypes.Structure):
        _fields_ = [
            ("pMultipleTrustee", ctypes.c_void_p),
            ("MultipleTrusteeOperation", ctypes.c_int),
            ("TrusteeForm", ctypes.c_int),
            ("TrusteeType", ctypes.c_int),
            ("ptstrName", ctypes.c_void_p),
        ]

    class _EXPLICIT_ACCESS_W(ctypes.Structure):
        _fields_ = [
            ("grfAccessPermissions", wintypes.DWORD),
            ("grfAccessMode", ctypes.c_int),
            ("grfInheritance", wintypes.DWORD),
            ("Trustee", _TRUSTEE_W),
        ]

    class _ACE_HEADER(ctypes.Structure):
        _fields_ = [
            ("AceType", ctypes.c_ubyte),
            ("AceFlags", ctypes.c_ubyte),
            ("AceSize", wintypes.WORD),
            ("Mask", wintypes.DWORD),
        ]

    _kernel32.GetCurrentProcess.restype = wintypes.HANDLE
    _kernel32.LocalFree.argtypes = [ctypes.c_void_p]
    _kernel32.LocalFree.restype = ctypes.c_void_p
    _kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    _kernel32.CloseHandle.restype = wintypes.BOOL

    _advapi32.OpenProcessToken.argtypes = [wintypes.HANDLE, wintypes.DWORD, ctypes.POINTER(wintypes.HANDLE)]
    _advapi32.OpenProcessToken.restype = wintypes.BOOL
    _advapi32.GetTokenInformation.argtypes = [
        wintypes.HANDLE,
        wintypes.DWORD,
        ctypes.c_void_p,
        wintypes.DWORD,
        ctypes.POINTER(wintypes.DWORD),
    ]
    _advapi32.GetTokenInformation.restype = wintypes.BOOL
    _advapi32.GetNamedSecurityInfoW.argtypes = [
        wintypes.LPCWSTR,
        wintypes.DWORD,
        wintypes.DWORD,
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(ctypes.c_void_p),
    ]
    _advapi32.GetNamedSecurityInfoW.restype = wintypes.DWORD
    _advapi32.SetNamedSecurityInfoW.argtypes = [
        wintypes.LPCWSTR,
        wintypes.DWORD,
        wintypes.DWORD,
        ctypes.c_void_p,
        ctypes.c_void_p,
        ctypes.c_void_p,
        ctypes.c_void_p,
    ]
    _advapi32.SetNamedSecurityInfoW.restype = wintypes.DWORD
    _advapi32.GetAclInformation.argtypes = [ctypes.c_void_p, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD]
    _advapi32.GetAclInformation.restype = wintypes.BOOL
    _advapi32.GetAce.argtypes = [ctypes.c_void_p, wintypes.DWORD, ctypes.POINTER(ctypes.c_void_p)]
    _advapi32.GetAce.restype = wintypes.BOOL
    _advapi32.EqualSid.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
    _advapi32.EqualSid.restype = wintypes.BOOL
    _advapi32.ConvertStringSidToSidW.argtypes = [wintypes.LPCWSTR, ctypes.POINTER(ctypes.c_void_p)]
    _advapi32.ConvertStringSidToSidW.restype = wintypes.BOOL
    _advapi32.SetEntriesInAclW.argtypes = [
        wintypes.ULONG,
        ctypes.POINTER(_EXPLICIT_ACCESS_W),
        ctypes.c_void_p,
        ctypes.POINTER(ctypes.c_void_p),
    ]
    _advapi32.SetEntriesInAclW.restype = wintypes.DWORD
    _advapi32.GetLengthSid.argtypes = [ctypes.c_void_p]
    _advapi32.GetLengthSid.restype = wintypes.DWORD


def _current_user_sid_bytes() -> bytes:
    token = wintypes.HANDLE()
    if not _advapi32.OpenProcessToken(_kernel32.GetCurrentProcess(), TOKEN_QUERY, ctypes.byref(token)):
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        needed = wintypes.DWORD(0)
        _advapi32.GetTokenInformation(token, TOKEN_USER_INFO_CLASS, None, 0, ctypes.byref(needed))
        buf = ctypes.create_string_buffer(needed.value)
        if not _advapi32.GetTokenInformation(token, TOKEN_USER_INFO_CLASS, buf, needed, ctypes.byref(needed)):
            raise ctypes.WinError(ctypes.get_last_error())
        tu = _TOKEN_USER.from_buffer(buf)
        length = _advapi32.GetLengthSid(tu.User.Sid)
        return ctypes.string_at(tu.User.Sid, length)
    finally:
        _kernel32.CloseHandle(token)


def _sid_bytes_from_string(sddl: str) -> bytes:
    psid = ctypes.c_void_p()
    if not _advapi32.ConvertStringSidToSidW(sddl, ctypes.byref(psid)):
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        return ctypes.string_at(psid.value, _advapi32.GetLengthSid(psid.value))
    finally:
        _kernel32.LocalFree(psid)


def _sid_in(sid_ptr: int, allowed: list[bytes]) -> bool:
    for item in allowed:
        buf = ctypes.create_string_buffer(item, len(item))
        if _advapi32.EqualSid(sid_ptr, ctypes.addressof(buf)):
            return True
    return False


def _inspect(path: Path, trusted_sids: list[bytes]) -> tuple[bool, bool, bool]:
    """Return `(owner_trusted, others_read, others_write)` for `path`."""
    owner_sid = ctypes.c_void_p()
    dacl = ctypes.c_void_p()
    sd = ctypes.c_void_p()
    err = _advapi32.GetNamedSecurityInfoW(
        str(path),
        SE_FILE_OBJECT,
        OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
        ctypes.byref(owner_sid),
        None,
        ctypes.byref(dacl),
        None,
        ctypes.byref(sd),
    )
    if err != 0:
        raise ctypes.WinError(err)
    try:
        owner_ok = bool(owner_sid.value and _sid_in(owner_sid.value, trusted_sids))
        if not dacl.value:
            # Null DACL grants Everyone full control.
            return owner_ok, True, True
        info = _ACL_SIZE_INFORMATION()
        if not _advapi32.GetAclInformation(dacl, ctypes.byref(info), ctypes.sizeof(info), ACL_SIZE_INFORMATION_CLASS):
            raise ctypes.WinError(ctypes.get_last_error())
        others_read = False
        others_write = False
        for i in range(info.AceCount):
            ace_ptr = ctypes.c_void_p()
            if not _advapi32.GetAce(dacl, i, ctypes.byref(ace_ptr)):
                continue
            hdr = _ACE_HEADER.from_address(ace_ptr.value)
            if hdr.AceFlags & INHERIT_ONLY_ACE:
                continue
            if hdr.AceType != ACCESS_ALLOWED_ACE_TYPE:
                continue
            ace_sid_ptr = ace_ptr.value + 8
            if _sid_in(ace_sid_ptr, trusted_sids):
                continue
            if hdr.Mask & WRITE_MASK:
                others_write = True
            if hdr.Mask & READ_MASK:
                others_read = True
        return owner_ok, others_read, others_write
    finally:
        _kernel32.LocalFree(sd)


def check_private(path: Path) -> tuple[bool, bool, bool]:
    """Return `(owned_by_current_user, others_read, others_write)` on Windows."""
    if not is_available():
        return True, False, False
    user = _current_user_sid_bytes()
    owner_only = [user]
    owner_ok, _, _ = _inspect(path, owner_only)
    trusted = [user, _sid_bytes_from_string(SID_SYSTEM), _sid_bytes_from_string(SID_ADMINS)]
    if owner_ok:
        trusted.append(_sid_bytes_from_string(SID_OWNER_RIGHTS))
    _, others_read, others_write = _inspect(path, trusted)
    return owner_ok, others_read, others_write


def is_trusted_path(path: Path) -> bool:
    """True when `path` is owned by user/SYSTEM/Admins and no one else can write it."""
    if not is_available():
        return False
    try:
        trusted = [
            _current_user_sid_bytes(),
            _sid_bytes_from_string(SID_SYSTEM),
            _sid_bytes_from_string(SID_ADMINS),
            _sid_bytes_from_string(SID_OWNER_RIGHTS),
        ]
        owner_ok, _, others_write = _inspect(path, trusted)
        return owner_ok and not others_write
    except OSError:
        return False


def restrict_owner_only(path: Path, *, is_dir: bool | None = None) -> None:
    """Replace `path`'s DACL with a protected owner-only DACL (user + SYSTEM)."""
    if not is_available():
        return
    if is_dir is None:
        is_dir = path.is_dir()
    inherit = (OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE) if is_dir else NO_INHERITANCE
    user_sid = _current_user_sid_bytes()
    sys_sid = _sid_bytes_from_string(SID_SYSTEM)
    user_buf = ctypes.create_string_buffer(user_sid, len(user_sid))
    sys_buf = ctypes.create_string_buffer(sys_sid, len(sys_sid))

    entries = (_EXPLICIT_ACCESS_W * 2)()
    for idx, ptr in enumerate((ctypes.addressof(user_buf), ctypes.addressof(sys_buf))):
        entries[idx].grfAccessPermissions = FILE_ALL_ACCESS
        entries[idx].grfAccessMode = SET_ACCESS
        entries[idx].grfInheritance = inherit
        entries[idx].Trustee.pMultipleTrustee = None
        entries[idx].Trustee.MultipleTrusteeOperation = 0
        entries[idx].Trustee.TrusteeForm = TRUSTEE_IS_SID
        entries[idx].Trustee.TrusteeType = TRUSTEE_IS_UNKNOWN
        entries[idx].Trustee.ptstrName = ptr

    new_dacl = ctypes.c_void_p()
    err = _advapi32.SetEntriesInAclW(2, entries, None, ctypes.byref(new_dacl))
    if err != 0:
        raise ctypes.WinError(err)
    try:
        err = _advapi32.SetNamedSecurityInfoW(
            str(path),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            new_dacl,
            None,
        )
        if err != 0:
            raise ctypes.WinError(err)
    finally:
        _kernel32.LocalFree(new_dacl)


def ensure_private_dir(path: Path) -> None:
    """Ensure `path` exists and only the current user (plus SYSTEM) can access it."""
    if not is_available():
        return
    if not path.exists():
        path.mkdir(parents=True, exist_ok=True)
        restrict_owner_only(path, is_dir=True)
        return
    owner_ok, others_read, others_write = check_private(path)
    if not owner_ok or others_write:
        raise PermissionError("~/.freefall must be private (owner-only ACL)")
    if others_read:
        restrict_owner_only(path, is_dir=True)


def grant_sid_access(path: Path, sddl_sid: str, mask: int) -> None:
    """Merge an access-allowed ACE for `sddl_sid` into `path`'s existing DACL (for tests)."""
    if not is_available():
        return
    old_dacl = ctypes.c_void_p()
    sd = ctypes.c_void_p()
    err = _advapi32.GetNamedSecurityInfoW(
        str(path),
        SE_FILE_OBJECT,
        DACL_SECURITY_INFORMATION,
        None,
        None,
        ctypes.byref(old_dacl),
        None,
        ctypes.byref(sd),
    )
    if err != 0:
        raise ctypes.WinError(err)
    try:
        sid = _sid_bytes_from_string(sddl_sid)
        sid_buf = ctypes.create_string_buffer(sid, len(sid))
        ea = _EXPLICIT_ACCESS_W()
        ea.grfAccessPermissions = mask
        ea.grfAccessMode = GRANT_ACCESS
        ea.grfInheritance = (OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE) if path.is_dir() else NO_INHERITANCE
        ea.Trustee.pMultipleTrustee = None
        ea.Trustee.MultipleTrusteeOperation = 0
        ea.Trustee.TrusteeForm = TRUSTEE_IS_SID
        ea.Trustee.TrusteeType = TRUSTEE_IS_UNKNOWN
        ea.Trustee.ptstrName = ctypes.addressof(sid_buf)
        new_dacl = ctypes.c_void_p()
        err = _advapi32.SetEntriesInAclW(1, ctypes.byref(ea), old_dacl, ctypes.byref(new_dacl))
        if err != 0:
            raise ctypes.WinError(err)
        try:
            err = _advapi32.SetNamedSecurityInfoW(
                str(path),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                None,
                None,
                new_dacl,
                None,
            )
            if err != 0:
                raise ctypes.WinError(err)
        finally:
            _kernel32.LocalFree(new_dacl)
    finally:
        _kernel32.LocalFree(sd)
