"""Download and cache real open-source linguistic datasets for BornoFlow.

Primary sources:
1. Google Dakshina Dataset v1.0 (Bengali `bn` subset only):
   Stream-extracted from GCS tarball with HTTP Range resume & retries so we
   only fetch ~90-100 MB (the `bn/` prefix) instead of the full 2.0 GB archive.
   Clean fallback if GCS fails: AI4Bharat Aksharantar Bengali (`ben.zip`).
2. CMU Pronouncing Dictionary (`cmudict.dict`, ~134k English ARPAbet entries):
   Fetched from cmusphinx/cmudict on GitHub (with fallback mirror).
"""

from __future__ import annotations

import argparse
import io
import json
import sys
import tarfile
import time
import zipfile
from pathlib import Path
from typing import Any

import requests
from tqdm import tqdm

PIPELINE_DIR = Path(__file__).resolve().parent
RAW_DIR = PIPELINE_DIR / "raw_data"
DAKSHINA_DIR = RAW_DIR / "dakshina_bn"
CMU_DIR = RAW_DIR / "cmudict"
FALLBACK_DIR = RAW_DIR / "fallback"
MANIFEST_PATH = RAW_DIR / "manifest.json"

DAKSHINA_TAR_URL = (
    "https://storage.googleapis.com/gresearch/dakshina/dakshina_dataset_v1.0.tar"
)
DAKSHINA_BN_PREFIX = "dakshina_dataset_v1.0/bn"

AKSHARANTAR_BEN_URL = (
    "https://huggingface.co/datasets/ai4bharat/Aksharantar/resolve/main/ben.zip"
)

CMUDICT_URLS = [
    "https://raw.githubusercontent.com/cmusphinx/cmudict/master/cmudict.dict",
    "https://raw.githubusercontent.com/Alexir/CMUdict/master/cmudict-0.7b",
]

USER_AGENT = "BornoFlow-DataPipeline/0.1"
TAR_BLOCK = 512


class RangeTarReader:
    """Resumable sequential reader over an HTTP resource using Range requests.

    Avoids aborting the entire download when a long TLS stream hits a transient
    socket/SSL record error (e.g., GCS connection reset).
    """

    def __init__(self, url: str, timeout: int = 45, max_retries: int = 8) -> None:
        self.url = url
        self.timeout = timeout
        self.max_retries = max_retries
        self.session = requests.Session()
        self.session.headers.update({"User-Agent": USER_AGENT})
        self.offset = 0
        self._resp: requests.Response | None = None
        self._iter = None
        self._buf = bytearray()

    def _open_stream(self) -> None:
        self.close_stream()
        headers = {"Range": f"bytes={self.offset}-"} if self.offset > 0 else {}
        resp = self.session.get(
            self.url, headers=headers, stream=True, timeout=self.timeout
        )
        if self.offset > 0 and resp.status_code != 206:
            raise RuntimeError(
                f"Server did not honor Range request (HTTP {resp.status_code}) at byte {self.offset}"
            )
        resp.raise_for_status()
        self._resp = resp
        self._iter = resp.iter_content(chunk_size=128 * 1024)

    def read_exact(self, n: int) -> bytes:
        """Read exactly n bytes, or fewer only on true EOF."""
        out = bytearray()
        retries = 0
        while len(out) < n:
            if not self._buf:
                try:
                    if self._iter is None:
                        self._open_stream()
                    chunk = next(self._iter, None)
                    if chunk is None:
                        break
                    self._buf.extend(chunk)
                    retries = 0
                except (requests.RequestException, OSError) as exc:
                    retries += 1
                    self.close_stream()
                    if retries > self.max_retries:
                        raise RuntimeError(
                            f"Exceeded {self.max_retries} retries at byte {self.offset}: {exc}"
                        ) from exc
                    wait_s = min(2**retries, 15)
                    print(
                        f"  [retry {retries}/{self.max_retries}] stream interrupted at "
                        f"{self.offset / (1024 * 1024):.1f} MB ({exc}); resuming in {wait_s}s..."
                    )
                    time.sleep(wait_s)
                    continue
            need = n - len(out)
            take = min(need, len(self._buf))
            out.extend(self._buf[:take])
            del self._buf[:take]
            self.offset += take
        return bytes(out)

    def close_stream(self) -> None:
        if self._resp is not None:
            try:
                self._resp.close()
            except Exception:
                pass
        self._resp = None
        self._iter = None

    def close(self) -> None:
        self.close_stream()
        self.session.close()


def _parse_tar_header(header: bytes) -> tuple[tarfile.TarInfo | None, bool]:
    """Parse one 512-byte POSIX tar header block."""
    if len(header) < TAR_BLOCK or header == b"\x00" * TAR_BLOCK:
        return None, True
    info = tarfile.TarInfo.frombuf(header, encoding="utf-8", errors="surrogateescape")
    return info, False


def _dakshina_bn_complete() -> bool:
    marker = DAKSHINA_DIR / ".complete"
    if not marker.exists():
        return False
    train_lex = DAKSHINA_DIR / "lexicons" / "bn.translit.sampled.train.tsv"
    wiki_valid = DAKSHINA_DIR / "native_script_wikipedia" / "bn.wiki-filt.valid.text.shuf.txt.gz"
    return train_lex.exists() and train_lex.stat().st_size > 0 and wiki_valid.exists()


def fetch_dakshina_bn(force: bool = False) -> dict[str, Any]:
    """Stream-extract only `dakshina_dataset_v1.0/bn/` from the GCS tarball."""
    if not force and _dakshina_bn_complete():
        files = sorted(
            str(p.relative_to(RAW_DIR)).replace("\\", "/")
            for p in DAKSHINA_DIR.rglob("*")
            if p.is_file() and p.name != ".complete"
        )
        print(f"[cache] Google Dakshina bn already cached ({len(files)} files).")
        return {"source": "dakshina_gcs", "url": DAKSHINA_TAR_URL, "files": files}

    DAKSHINA_DIR.mkdir(parents=True, exist_ok=True)
    reader = RangeTarReader(DAKSHINA_TAR_URL)
    extracted: list[str] = []
    seen_bn = False
    long_name: str | None = None
    total_extracted_bytes = 0

    print(f"[download] Streaming Bengali (bn) subset from {DAKSHINA_TAR_URL} ...")
    try:
        while True:
            hdr = reader.read_exact(TAR_BLOCK)
            if not hdr:
                break
            info, is_eof = _parse_tar_header(hdr)
            if is_eof or info is None:
                break

            name = long_name if long_name is not None else info.name
            long_name = None

            padded_size = ((info.size + TAR_BLOCK - 1) // TAR_BLOCK) * TAR_BLOCK

            # Handle GNU long name metadata block if encountered.
            if info.type == tarfile.GNUTYPE_LONGNAME:
                data = reader.read_exact(padded_size)
                long_name = data[: info.size].rstrip(b"\x00").decode("utf-8", errors="replace")
                continue

            # Skip PAX extended headers safely.
            if info.type in (tarfile.XHDTYPE, tarfile.XGLTYPE):
                _ = reader.read_exact(padded_size)
                continue

            normalized = name.lstrip("./")
            in_bn = (
                normalized == DAKSHINA_BN_PREFIX
                or normalized.startswith(DAKSHINA_BN_PREFIX + "/")
            )

            if in_bn:
                seen_bn = True
                rel = normalized[len(DAKSHINA_BN_PREFIX) :].lstrip("/")
                if info.isdir() or not rel:
                    if rel:
                        (DAKSHINA_DIR / rel).mkdir(parents=True, exist_ok=True)
                    if padded_size:
                        _ = reader.read_exact(padded_size)
                    continue

                dest = DAKSHINA_DIR / rel
                dest.parent.mkdir(parents=True, exist_ok=True)
                tmp = dest.with_suffix(dest.suffix + ".part")
                remaining = info.size
                print(f"  -> extracting bn/{rel} ({info.size / (1024 * 1024):.2f} MB)")
                with tqdm(
                    total=info.size,
                    unit="B",
                    unit_scale=True,
                    unit_divisor=1024,
                    leave=False,
                    disable=info.size < 256 * 1024,
                ) as pbar:
                    with tmp.open("wb") as fh:
                        while remaining > 0:
                            chunk = reader.read_exact(min(256 * 1024, remaining))
                            if not chunk:
                                raise RuntimeError(f"Unexpected EOF while reading {normalized}")
                            fh.write(chunk)
                            remaining -= len(chunk)
                            pbar.update(len(chunk))
                pad = padded_size - info.size
                if pad > 0:
                    _ = reader.read_exact(pad)
                tmp.replace(dest)
                total_extracted_bytes += info.size
                extracted.append(str(dest.relative_to(RAW_DIR)).replace("\\", "/"))
            else:
                if seen_bn:
                    print(
                        f"  [done] Reached '{normalized}'; stopped stream early "
                        f"(read {reader.offset / (1024 * 1024):.1f} MB total, "
                        f"extracted {total_extracted_bytes / (1024 * 1024):.1f} MB)."
                    )
                    break
                # Skip unrelated entry before bn/ if tarball order ever differs.
                left = padded_size
                while left > 0:
                    chunk = reader.read_exact(min(512 * 1024, left))
                    if not chunk:
                        break
                    left -= len(chunk)
    finally:
        reader.close()

    if not extracted:
        raise RuntimeError("No bn/ files were extracted from Dakshina tarball.")

    (DAKSHINA_DIR / ".complete").write_text(
        json.dumps({"files": extracted, "bytes": total_extracted_bytes}, indent=2),
        encoding="utf-8",
    )
    return {
        "source": "dakshina_gcs",
        "url": DAKSHINA_TAR_URL,
        "bytes": total_extracted_bytes,
        "files": extracted,
    }


def _download_file(url: str, dest: Path, timeout: int = 45, max_retries: int = 4) -> int:
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_suffix(dest.suffix + ".part")
    for attempt in range(1, max_retries + 1):
        try:
            with requests.get(
                url,
                stream=True,
                timeout=timeout,
                headers={"User-Agent": USER_AGENT},
            ) as resp:
                resp.raise_for_status()
                total = int(resp.headers.get("Content-Length", 0)) or None
                with tqdm(
                    total=total,
                    unit="B",
                    unit_scale=True,
                    unit_divisor=1024,
                    desc=dest.name,
                    leave=False,
                ) as pbar:
                    with tmp.open("wb") as fh:
                        for chunk in resp.iter_content(chunk_size=128 * 1024):
                            if chunk:
                                fh.write(chunk)
                                pbar.update(len(chunk))
            tmp.replace(dest)
            return dest.stat().st_size
        except (requests.RequestException, OSError) as exc:
            if tmp.exists():
                tmp.unlink(missing_ok=True)
            if attempt == max_retries:
                raise
            wait_s = min(2**attempt, 10)
            print(f"  [retry {attempt}/{max_retries}] {url} failed ({exc}); waiting {wait_s}s...")
            time.sleep(wait_s)
    return 0


def fetch_aksharantar_fallback(force: bool = False) -> dict[str, Any]:
    """Fallback transliteration dataset: AI4Bharat Aksharantar Bengali (`ben.zip`)."""
    zip_path = FALLBACK_DIR / "ben.zip"
    extract_dir = FALLBACK_DIR / "aksharantar_ben"
    marker = extract_dir / ".complete"

    if not force and marker.exists():
        files = sorted(
            str(p.relative_to(RAW_DIR)).replace("\\", "/")
            for p in extract_dir.rglob("*.json")
        )
        print(f"[cache] Aksharantar Bengali fallback already cached ({len(files)} files).")
        return {"source": "aksharantar_hf_fallback", "url": AKSHARANTAR_BEN_URL, "files": files}

    print(f"[fallback] Downloading Aksharantar Bengali from {AKSHARANTAR_BEN_URL} ...")
    size = _download_file(AKSHARANTAR_BEN_URL, zip_path, timeout=60)
    extract_dir.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(zip_path, "r") as zf:
        zf.extractall(extract_dir)
    files = sorted(
        str(p.relative_to(RAW_DIR)).replace("\\", "/")
        for p in extract_dir.rglob("*")
        if p.is_file() and p.name != ".complete"
    )
    marker.write_text(json.dumps({"files": files}, indent=2), encoding="utf-8")
    return {
        "source": "aksharantar_hf_fallback",
        "url": AKSHARANTAR_BEN_URL,
        "bytes": size,
        "files": files,
    }


def fetch_cmudict(force: bool = False) -> dict[str, Any]:
    """Download CMU Pronouncing Dictionary (~134k English ARPAbet entries)."""
    dest = CMU_DIR / "cmudict.dict"
    if not force and dest.exists() and dest.stat().st_size > 1_000_000:
        print(f"[cache] CMUdict already cached ({dest.stat().st_size / (1024 * 1024):.2f} MB).")
        return {
            "source": "cmudict_github",
            "url": CMUDICT_URLS[0],
            "bytes": dest.stat().st_size,
            "files": [str(dest.relative_to(RAW_DIR)).replace("\\", "/")],
        }

    last_err: Exception | None = None
    for url in CMUDICT_URLS:
        print(f"[download] Fetching CMUdict from {url} ...")
        try:
            size = _download_file(url, dest)
            print(f"  -> saved cmudict.dict ({size / (1024 * 1024):.2f} MB)")
            return {
                "source": "cmudict_github",
                "url": url,
                "bytes": size,
                "files": [str(dest.relative_to(RAW_DIR)).replace("\\", "/")],
            }
        except Exception as exc:
            last_err = exc
            print(f"  [warn] failed from {url}: {exc}")
    raise RuntimeError(f"All CMUdict mirrors failed: {last_err}")


def main() -> int:
    parser = argparse.ArgumentParser(description="Fetch BornoFlow offline linguistic datasets.")
    parser.add_argument("--force", action="store_true", help="Re-download cached files.")
    parser.add_argument(
        "--with-fallback",
        action="store_true",
        help="Also fetch Aksharantar Bengali even when Dakshina succeeds.",
    )
    parser.add_argument(
        "--use-fallback",
        action="store_true",
        help="Skip GCS Dakshina and use Aksharantar Bengali directly.",
    )
    args = parser.parse_args()

    RAW_DIR.mkdir(parents=True, exist_ok=True)
    manifest: dict[str, Any] = {
        "fetched_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "sources": {},
    }

    if args.use_fallback:
        manifest["sources"]["bangla"] = fetch_aksharantar_fallback(force=args.force)
    else:
        try:
            manifest["sources"]["bangla"] = fetch_dakshina_bn(force=args.force)
            if args.with_fallback:
                manifest["sources"]["bangla_extra"] = fetch_aksharantar_fallback(force=args.force)
        except Exception as exc:
            print(f"[warn] Dakshina GCS fetch failed ({exc}). Falling back to Aksharantar...")
            manifest["sources"]["bangla"] = fetch_aksharantar_fallback(force=args.force)

    manifest["sources"]["english_cmudict"] = fetch_cmudict(force=args.force)

    MANIFEST_PATH.write_text(json.dumps(manifest, indent=2, ensure_ascii=False), encoding="utf-8")
    print(f"[ok] Manifest written to {MANIFEST_PATH}")
    return 0


if __name__ == "__main__":
    # Ensure UTF-8 console output on Windows.
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    raise SystemExit(main())
