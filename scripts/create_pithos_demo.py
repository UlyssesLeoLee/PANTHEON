"""Create a sample PITHOS data directory (WAL format v1). Not for production datasets."""
import json
import struct
import zlib
from pathlib import Path


def frame(op, namespace, key, value=b""):
    ns, k = namespace.encode(), key.encode()
    payload = struct.pack("<BHII", op, len(ns), len(k), len(value)) + ns + k + value
    return b"PDB1" + struct.pack("<I", len(payload)) + payload + struct.pack("<I", zlib.crc32(payload))


def put(namespace, key, value):
    return frame(1, namespace, key, value if isinstance(value, bytes) else value.encode())


def doc(namespace, key, **fields):
    return put(namespace, key, json.dumps(fields, ensure_ascii=False))


root = Path(__file__).resolve().parent.parent / "data" / "pithos-demo"
root.mkdir(parents=True, exist_ok=True)
(root / "kv.wal").write_bytes(b"".join([
    put("app", "user:1", "Ada"), put("app", "user:2", "Grace Hopper"), put("app", "user:1", "Ada Lovelace"),
    put("app", "session:9f", "active"), put("app", "avatar:1", bytes(range(200, 256))), frame(2, "app", "session:9f"),
    *[put("metrics", f"day:{day:03}", str(day * 37 % 101)) for day in range(1, 151)],
    put("config", "theme", "light"), put("config", "theme", "dark"),
]))
(root / "document.wal").write_bytes(b"".join([
    doc("orders", "order:1001", status="pending", total=12800, items=[{"sku": "A-1", "qty": 2}]),
    doc("orders", "order:1002", status="paid", total=560, items=[]),
    doc("orders", "order:1001", status="shipped", total=12800, items=[{"sku": "A-1", "qty": 2}], note="已发货"),
]))
print(root)
