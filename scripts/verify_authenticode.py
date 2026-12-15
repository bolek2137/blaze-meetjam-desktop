#!/usr/bin/env python3
"""Verify that a Windows PE file contains an Authenticode signature table.

This is a structural check used by the release pipeline before packaging. It
does not replace Windows trust-chain validation; use `signtool verify /pa`
or `osslsigncode verify` on a machine with the signing CA chain for that.
"""
from __future__ import annotations

import json
import struct
import sys
from pathlib import Path


def fail(message: str) -> int:
    print(f"authenticode: {message}", file=sys.stderr)
    return 1


def verify(path: Path) -> int:
    data = path.read_bytes()
    if len(data) < 0x40 or data[:2] != b"MZ":
        return fail(f"{path} is not an MZ executable")
    pe_offset = struct.unpack_from("<I", data, 0x3C)[0]
    if pe_offset + 24 > len(data) or data[pe_offset : pe_offset + 4] != b"PE\0\0":
        return fail(f"{path} has no valid PE header")

    optional_offset = pe_offset + 24
    magic = struct.unpack_from("<H", data, optional_offset)[0]
    if magic == 0x10B:  # PE32
        data_directory = optional_offset + 96
    elif magic == 0x20B:  # PE32+
        data_directory = optional_offset + 112
    else:
        return fail(f"{path} has unknown optional-header magic {magic:#x}")

    # IMAGE_DIRECTORY_ENTRY_SECURITY is entry 4. Unlike other directories it
    # contains a file offset, not a relative virtual address.
    entry_offset = data_directory + 4 * 8
    if entry_offset + 8 > len(data):
        return fail(f"{path} is truncated before its security directory")
    cert_offset, cert_size = struct.unpack_from("<II", data, entry_offset)
    if cert_size == 0 or cert_offset == 0:
        return fail(f"{path} is not Authenticode-signed")
    if cert_offset + cert_size > len(data) or cert_size < 8:
        return fail(f"{path} has an invalid certificate table")

    length, revision, cert_type = struct.unpack_from("<IHH", data, cert_offset)
    if length < 8 or cert_offset + length > len(data):
        return fail(f"{path} has an invalid WIN_CERTIFICATE entry")
    if cert_type != 0x0002:  # WIN_CERT_TYPE_PKCS_SIGNED_DATA
        return fail(f"{path} certificate table has unexpected type {cert_type:#x}")

    print(
        json.dumps(
            {
                "path": str(path),
                "signed": True,
                "certificate_table_size": cert_size,
                "revision": hex(revision),
                "type": hex(cert_type),
            }
        )
    )
    return 0


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {sys.argv[0]} <exe-or-dll>")
    raise SystemExit(verify(Path(sys.argv[1])))