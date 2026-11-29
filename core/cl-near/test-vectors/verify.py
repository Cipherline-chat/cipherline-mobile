#!/usr/bin/env python3
"""Independent re-computation of test-vectors/near-v1.json (Python `cryptography` + stdlib only).
Run: python3 verify.py   (exit 0 and "ALL OK" when every vector reproduces)."""
import base64, hashlib, hmac, json, os, sys
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from cryptography.hazmat.primitives import serialization

V = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "near-v1.json")))
bad = 0
def check(name, got, want):
    global bad
    ok = got == want
    print(("ok   " if ok else "FAIL ") + name)
    if not ok:
        bad += 1; print("   got ", got); print("   want", want)

h = bytes.fromhex
b64u = lambda b: base64.urlsafe_b64encode(b).rstrip(b"=").decode()
def hkdf_extract(salt, ikm): return hmac.new(salt, ikm, hashlib.sha256).digest()
def hkdf_expand(prk, info, n):
    out, t, i = b"", b"", 1
    while len(out) < n:
        t = hmac.new(prk, t + info + bytes([i]), hashlib.sha256).digest(); out += t; i += 1
    return out[:n]

link = V["inputs"]["link_id"]; en_priv = h(V["inputs"]["eN_priv_hex"]); ea_priv = h(V["inputs"]["eA_priv_hex"]); s = h(V["inputs"]["secret_hex"])
raw = lambda k: k.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
en_k, ea_k = X25519PrivateKey.from_private_bytes(en_priv), X25519PrivateKey.from_private_bytes(ea_priv)
en_pub, ea_pub = raw(en_k), raw(ea_k)
check("eN_pub", en_pub.hex(), V["keys"]["eN_pub_hex"]); check("eA_pub", ea_pub.hex(), V["keys"]["eA_pub_hex"])
S = en_k.exchange(X25519PublicKey.from_public_bytes(ea_pub))
check("S", S.hex(), V["keys"]["S_hex"])
K = hkdf_expand(hkdf_extract(s, S), b"cipherline-near:v1:" + link.encode(), 32)
check("K", K.hex(), V["keys"]["K_hex"])
conf, relay, ble, lan, xfer = (hkdf_expand(K, l.encode(), n) for l, n in (("confirm", 32), ("relay", 32), ("ble", 16), ("lan", 32), ("xfer", 32)))
for name, val in (("K_conf", conf), ("K_relay", relay), ("K_ble", ble), ("K_lan", lan), ("K_xfer", xfer)):
    check(name, val.hex(), V["keys"][name + "_hex"])

check("qr near", f"cipherline://near/1?i={link}&k={b64u(en_pub)}&s={b64u(s)}", V["qr"]["near"])
b32 = lambda b: base64.b32encode(b).decode().rstrip("=")
lid = base64.urlsafe_b64decode(link + "==")
check("qr near compact", "CLN1:" + b32(bytes([1, 1]) + lid + en_pub + s), V["qr"]["near_compact"])
check("qr invite compact", "CLN1:" + b32(bytes([1, 2]) + lid + s), V["qr"]["invite_compact"])
check("qr invite", f"cipherline://near-invite/1?i={link}&s={b64u(s)}", V["qr"]["invite"])

# typed code: 40 bits, Crockford, XXXX-XXXX
ALPHA = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
n = int.from_bytes(h(V["typed_code"]["bytes_hex"]), "big")
disp = "".join(ALPHA[(n >> (35 - 5 * i)) & 31] for i in range(8)); disp = disp[:4] + "-" + disp[4:]
check("typed display", disp, V["typed_code"]["display"])
check("typed secret version", V["typed_code"]["typed_secret_version"], 2)
# F8: the v1 HKDF value must NOT be the secret any more
check("typed secret is not the retired v1 hkdf", hkdf_expand(hkdf_extract(link.encode(), disp.encode()), b"cipherline-near-typed:v1", 16).hex() != V["typed_code"]["typed_s_hex"], True)

try:
    from argon2.low_level import hash_secret_raw, Type
    check("typed lookup hash (argon2id)", hash_secret_raw(disp.encode(), b"cipherline-near-code:v1", time_cost=3, memory_cost=65536, parallelism=1, hash_len=32, type=Type.ID, version=19).hex(), V["typed_code"]["lookup_hash_hex"])
    check("typed secret v2 (argon2id, salt bound to the link id)", hash_secret_raw(disp.encode(), b"cipherline-near-typed:v2:" + link.encode(), time_cost=3, memory_cost=65536, parallelism=1, hash_len=32, type=Type.ID, version=19)[:16].hex(), V["typed_code"]["typed_s_hex"])
except ImportError:
    print("skip typed lookup hash and typed secret v2 (pip install argon2-cffi to check them)")

# hello
confA = hmac.new(conf, b"A" + link.encode() + en_pub + ea_pub, hashlib.sha256).digest()
ik = h(V["hello_ack"]["ik_hex"])
confN = hmac.new(conf, b"N" + link.encode() + en_pub + ea_pub + ik, hashlib.sha256).digest()  # F4: N's identity key is under the MAC
check("conf A", confA.hex(), V["hello"]["conf_A_hex"]); check("conf N (covers ik)", confN.hex(), V["hello_ack"]["conf_N_hex"])
check("hello_ack plaintext", json.dumps({"t": "hello_ack", "conf": b64u(confN), "ik": b64u(ik)}, separators=(",", ":")), V["hello_ack"]["plaintext"])
check("hello body", json.dumps({"t": "hello", "ea": b64u(ea_pub), "conf": b64u(confA)}, separators=(",", ":")), V["hello"]["body"])

# sealed messages
for key, frm in (("sealed_from_n", "n"), ("sealed_from_a", "a")):
    e = V[key]; aad = ("near-relay:v1:" + link + frm + str(e["seq"])).encode()
    check(key + " aad", aad.decode(), e["aad"])
    body = h(e["nonce_hex"]) + AESGCM(relay).encrypt(h(e["nonce_hex"]), e["plaintext"].encode(), aad)
    check(key + " body", body.hex(), e["body_hex"])

# ble
r = h(V["ble"]["r_hex"]); enc = Cipher(algorithms.AES(ble), modes.ECB()).encryptor()
u = enc.update(r + b"CLN1") + enc.finalize()
check("ble uuid", u.hex(), V["ble"]["uuid_hex"])
x = u.hex(); check("ble uuid text", f"{x[0:8]}-{x[8:12]}-{x[12:16]}-{x[16:20]}-{x[20:32]}", V["ble"]["uuid"])
check("ble heard mac", hmac.new(conf, b"ble" + r, hashlib.sha256).hexdigest(), V["ble"]["heard_mac_hex"])
check("ble ack mac (L1)", hmac.new(conf, b"ble-ack" + r, hashlib.sha256).hexdigest(), V["ble"]["ack_mac_hex"])
check("ble ack differs from heard", V["ble"]["ack_mac_hex"] != V["ble"]["heard_mac_hex"], True)

# lan role MACs + frame
e = h(V["lan"]["exporter_hex_for_mac_vector"])
md = hmac.new(lan, b"dialer" + e, hashlib.sha256).digest(); ml = hmac.new(lan, b"listener" + e, hashlib.sha256).digest()
check("lan mac dialer", md.hex(), V["lan"]["mac_dialer_hex"]); check("lan mac listener", ml.hex(), V["lan"]["mac_listener_hex"])
check("auth frame", ((1 + 32).to_bytes(4, "big") + b"\x01" + md).hex(), V["lan"]["first_frame_hex"])

check("approval v2", "cipherline-link-approve:v2:11111111-1111-4111-8111-111111111111:22222222-2222-4222-8222-222222222222:" + link + ":a2V5LWZvci10ZXN0cy1vbmx5LTMyLWJ5dGVzISE=:ble:1763500000", V["approval_v2"])

# on-link: independent implementation of the rule (F3: effective prefix capped at /24 and /64; virtual interfaces never match)
import ipaddress as ip
def on_link(c, ifs):
    """ifs: list of (ip_interface, is_virtual)."""
    a = ip.ip_address(c)
    if a.version == 6 and a.ipv4_mapped: a = a.ipv4_mapped
    if a.is_unspecified or a.is_loopback or a.is_multicast: return False
    ifs = [i for i, virt in ifs if not virt]
    if a.version == 4:
        if a == ip.ip_address("255.255.255.255") or a in ip.ip_network("100.64.0.0/10"): return False
        if not (a.is_private and not a.is_loopback) and not a.is_link_local: return False
        if not (any(a in n for n in map(ip.ip_network, ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "169.254.0.0/16")))): return False
        for i in ifs:
            if i.version != 4 or i.network.prefixlen == 0: continue
            eff = i.network.prefixlen if i.ip.is_link_local else max(i.network.prefixlen, 24)
            n = ip.ip_interface(f"{i.ip}/{eff}").network
            if a in n and a != i.ip and (n.prefixlen > 30 or a not in (n.network_address, n.broadcast_address)): return True
        return False
    if a in ip.ip_network("fe80::/64"):
        return any(i.version == 6 and i.ip in ip.ip_network("fe80::/64") and i.ip != a for i in ifs)
    if a in ip.ip_network("fc00::/7"):
        for i in ifs:
            if i.version == 6 and i.ip in ip.ip_network("fc00::/7") and i.ip != a:
                eff = max(i.network.prefixlen, 64)
                if a in ip.ip_interface(f"{i.ip}/{eff}").network: return True
        return False
    return False
BASE = [(ip.ip_interface("192.168.1.20/24"), False), (ip.ip_interface("fe80::1/64"), False), (ip.ip_interface("fd12:3456:789a:1::5/64"), False)]
for c in V["on_link"]["cases"]:
    check("on-link " + c["candidate"], on_link(c["candidate"], BASE), c["on_link"])
WIDE = [(ip.ip_interface("10.1.2.3/16"), False), (ip.ip_interface("fd12:3456:789a:1::5/48"), False)]
for c in V["on_link"]["wide_cases"]:
    check("on-link (capped /16 and /48) " + c["candidate"], on_link(c["candidate"], WIDE), c["on_link"])
VIRT = [(ip.ip_interface("172.17.0.1/24"), True), (ip.ip_interface("10.8.0.2/24"), True), (ip.ip_interface("172.28.80.1/20"), True)]
for c in V["on_link"]["virtual_cases"]:
    check("on-link (virtual interfaces) " + c["candidate"], on_link(c["candidate"], VIRT), c["on_link"])

# F5: relay auth
tok = h(V["relay_auth"]["token_hex"])
check("relay_auth_b64 = std b64 of sha256(token)", base64.b64encode(hashlib.sha256(tok).digest()).decode(), V["relay_auth"]["relay_auth_b64"])
check("auth_b64 = std b64 of the raw token", base64.b64encode(tok).decode(), V["relay_auth"]["auth_b64"])

# limits (F3 / F9 / L5)
check("limits", V["limits"], {"lan_offer_min_port": 1024, "lan_hop_limit": 1, "max_transfer_bytes_default": 64 << 30, "free_space_margin_bytes": 64 << 20})

# transfer container (contract 11.15): a v4 container under the raw container key K_xfer, recomputed from the plaintexts alone
T = V["transfer_container"]; xk = xfer
def iv_for(aad): return hmac.new(xk, b"cl4:xfer:iv:" + aad, hashlib.sha256).digest()[:12]
def frame_of(aad, pt):
    iv = iv_for(aad); ct = AESGCM(xk).encrypt(iv, pt, aad)
    return iv, len(iv + ct).to_bytes(4, "big") + iv + ct
salt = h(T["inputs"]["salt_hex"])
prefix = b"CL" + bytes([4, 1]) + salt + (1).to_bytes(4, "big")
check("xfer prefix", prefix.hex(), T["prefix_hex"])
off, refs, frames = 112, [], b""
for r in T["records"]:
    pt = h(r["plain_hex"]); aad = ("cl4:rec:1:" + r["id"]).encode()
    check("xfer aad " + r["id"], aad.decode(), r["aad"])
    check("xfer plain hash " + r["id"], hashlib.sha256(pt).hexdigest(), r["plain_sha256_hex"])
    iv, fr = frame_of(aad, pt)
    check("xfer iv " + r["id"], iv.hex(), r["iv_hex"]); check("xfer frame " + r["id"], fr.hex(), r["frame_hex"])
    check("xfer offset " + r["id"], off, r["container_offset"])
    refs.append({"id": r["id"], "offset": off, "len": len(fr), "size": len(pt), "hash": hashlib.sha256(pt).hexdigest(), "gen": 1})
    off += len(fr); frames += fr
index_json = json.dumps({"v": 4, "userId": T["inputs"]["user_id"], "createdAt": T["inputs"]["created_at"], "fingerprint": T["inputs"]["fingerprint"], "generation": 1, "records": refs}, separators=(",", ":"))
check("xfer index json", index_json, T["index"]["json"])
iv, index_frame = frame_of(b"cl4:index", index_json.encode())
check("xfer index iv", iv.hex(), T["index"]["iv_hex"]); check("xfer index frame", index_frame.hex(), T["index"]["frame_hex"])
check("xfer index offset", off, T["index"]["container_offset"])
cpt = off.to_bytes(8, "big") + len(index_frame).to_bytes(4, "big") + (1).to_bytes(4, "big")
caad = b"cl4:commit:1:" + prefix
check("xfer commit plain", cpt.hex(), T["commit"]["plain_hex"]); check("xfer commit aad", caad.hex(), T["commit"]["aad_hex"])
civ, _ = frame_of(caad, cpt); slot1 = civ + AESGCM(xk).encrypt(civ, cpt, caad)
check("xfer commit iv", civ.hex(), T["commit"]["iv_hex"]); check("xfer commit slot", slot1.hex(), T["commit"]["slot_hex"])
header = prefix + bytes(44) + slot1
check("xfer header", header.hex(), T["header_hex"]); check("xfer header len", len(header), 112)
check("xfer container", (header + frames + index_frame).hex(), T["container_hex"])
cont = h(T["container_hex"]); P = T["transfer"]["part_bytes"]
nparts = -(-len(cont) // P); fip = T["index"]["container_offset"] // P
order = [0] + [p for p in range(fip, nparts) if p != 0]; order += list(range(1, fip))
check("xfer send order", order, T["transfer"]["send_order"])
mrecs = []
for n, pv in zip(order, T["transfer"]["parts"]):
    chunk = cont[n * P:(n + 1) * P]
    check("xfer part %d" % n, (pv["id"], pv["container_offset"], pv["bytes"], pv["sha256"]), ("part:%06d" % n, n * P, len(chunk), hashlib.sha256(chunk).hexdigest()))
    mrecs.append({"id": "part:%06d" % n, "bytes": len(chunk), "sha256": hashlib.sha256(chunk).hexdigest()})
mj = json.dumps({"container_version": 4, "total_bytes": sum(m["bytes"] for m in mrecs), "record_count": len(mrecs), "records": mrecs, "options": {"include_attachments": True}, "sender_device_id": "dev-vector"}, separators=(",", ":"))
check("xfer manifest json", mj, T["transfer"]["manifest_json"]); check("xfer manifest digest", hashlib.sha256(mj.encode()).hexdigest(), T["transfer"]["manifest_sha256_hex"])

print("ALL OK" if not bad else f"{bad} FAILED"); sys.exit(1 if bad else 0)
