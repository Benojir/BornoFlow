"""Convert ARPAbet (CMUdict) English pronunciations into natural Bengali script.

Handles:
- Silent letters automatically via CMUdict phonetic transcriptions
  (e.g., psychology -> সাইকোলজি, knowledge -> নলেজ).
- Consonant clusters (pr/tr/dr/kr/gr/br/fr/pl/cl/gl/bl/fl, initial sk/st/sp/sm/sn/sl,
  medial reph r+C, nasal+stop conjuncts like nk/mp/nt/nd/ng).
- Natural loanword suffixes (-tion/-sion -> শন, -ture -> চার, -ment -> মেন্ট,
  -ness -> নেস, -ology -> ওলজি, -able/-ible -> এবল, -er/-or -> ার).
- Short vs long vowel quality disambiguated with light orthographic hints from
  the English spelling (e.g., pre- -> প্রে, o/au/aw -> অ/ো vs a -> আ/া).
- Canonical Bengali Unicode NFC normalization.
"""

from __future__ import annotations

import re
import unicodedata
from dataclasses import dataclass

HASANTA = "\u09CD"
ANUSVARA = "\u0982"
YA_PHALA_AA = "\u09CD\u09AF\u09BE"  # ্যা
YA_PHALA = "\u09CD\u09AF"  # ্য

CONSONANT_MAP: dict[str, str] = {
    "P": "প",
    "B": "ব",
    "T": "ট",
    "D": "ড",
    "K": "ক",
    "G": "গ",
    "CH": "চ",
    "JH": "জ",
    "F": "ফ",
    "V": "ভ",
    "TH": "থ",
    "DH": "দ",
    "S": "স",
    "Z": "জ",
    "SH": "শ",
    "ZH": "জ",
    "HH": "হ",
    "M": "ম",
    "N": "ন",
    "NG": ANUSVARA,
    "L": "ল",
    "R": "র",
}

VOWELS: frozenset[str] = frozenset({
    "AA", "AE", "AH", "AO", "AW", "AY",
    "EH", "ER", "EY",
    "IH", "IY",
    "OW", "OY",
    "UH", "UW",
})

STOPS: frozenset[str] = frozenset({"P", "B", "T", "D", "K", "G"})
FRICATIVES: frozenset[str] = frozenset({"F", "V", "TH", "DH", "S", "Z", "SH", "ZH"})
NASALS: frozenset[str] = frozenset({"M", "N"})

# Onset/medial pairs that form clean, natural Bengali conjuncts in loanwords.
INITIAL_S_CONJUNCTS: frozenset[str] = frozenset({"P", "T", "K", "M", "N", "L", "W"})
MEDIAL_STOP_R: frozenset[str] = frozenset({"P", "B", "T", "D", "K", "G", "F", "TH"})
MEDIAL_STOP_L: frozenset[str] = frozenset({"P", "B", "K", "G", "F", "S"})
MEDIAL_NASAL_HOMORGANIC: frozenset[tuple[str, str]] = frozenset({
    ("M", "P"), ("M", "B"),
    ("N", "T"), ("N", "D"), ("N", "CH"), ("N", "JH"),
    ("N", "S"), ("N", "Z"), ("N", "TH"), ("N", "DH"),
})
VALID_GENERAL_CONJUNCTS: frozenset[tuple[str, str]] = frozenset({
    ("K", "S"), ("K", "T"), ("K", "SH"),
    ("S", "T"), ("S", "K"), ("S", "P"),
    ("L", "T"), ("L", "D"), ("L", "M"), ("L", "P"), ("L", "K"),
    ("F", "T"), ("P", "T"), ("B", "D"),
    ("N", "K"), ("N", "G"),
    ("T", "CH"),
})

_STRESS_RE = re.compile(r"^([A-Z]+)([012])?$")


@dataclass(frozen=True)
class Phoneme:
    base: str
    stress: int | None

    @property
    def is_vowel(self) -> bool:
        return self.base in VOWELS


def parse_arpabet(raw_phones: str | list[str]) -> list[Phoneme]:
    """Parse an ARPAbet phoneme string or list into structured Phoneme objects."""
    tokens = raw_phones.split() if isinstance(raw_phones, str) else raw_phones
    out: list[Phoneme] = []
    for tok in tokens:
        m = _STRESS_RE.match(tok.strip().upper())
        if not m:
            continue
        base, stress = m.group(1), m.group(2)
        out.append(Phoneme(base=base, stress=int(stress) if stress is not None else None))
    return out


def _vowel_form(
    ph: Phoneme,
    *,
    standalone: bool,
    word: str,
    idx: int,
    phones: list[Phoneme],
) -> tuple[str, bool]:
    """Return (bangla_text, is_inherent_zero) for a vowel phoneme.

    When standalone=True (word-initial or immediately after another vowel),
    returns an independent vowel character. Otherwise returns a matra (kar)
    or empty string for the inherent 'অ' vowel.
    """
    b = ph.base
    s = ph.stress or 0
    n = len(phones)
    prev_b = phones[idx - 1].base if idx > 0 else ""
    next_b = phones[idx + 1].base if idx + 1 < n else ""
    is_final = idx == n - 1

    # --- Diphthongs ---
    if b == "AY":
        return ("আই", False) if standalone else ("াই", False)
    if b == "AW":
        return ("আউ", False) if standalone else ("াউ", False)
    if b == "OY":
        return ("অয়", False) if standalone else ("য়", False)

    # --- Front vowels ---
    if b in {"IY", "IH"}:
        # "pre-" loanword prefix (prediction -> প্রেডিকশন, presentation -> প্রেজেন্টেশন,
        # president -> প্রেসিডেন্ট). Keep প্রি for prefix/preview/previous/premium.
        if (
            idx == 2
            and prev_b == "R"
            and phones[0].base == "P"
            and word.startswith("pre")
            and not word.startswith(("prefix", "preview", "premium", "prequel", "previous", "preschool", "preheat", "prepaid"))
        ):
            return ("ে", False)
        if b == "IY":
            return ("ই", False) if standalone else ("ি", False)
        # "-edge" / "-ege" / "-et" / "-en" at word end
        if is_final:
            return ("ই", False) if standalone else ("ি", False)
        if next_b in {"JH", "CH"} and idx + 2 == n and ("edg" in word[-5:] or "eg" in word[-4:]):
            return ("ে", False)
        if s == 0 and word.endswith(("es", "ed")) and idx + 2 == n and next_b in {"Z", "S", "D", "T"}:
            return ("ে", False)
        return ("ই", False) if standalone else ("ি", False)

    if b == "EY":
        return ("এ", False) if standalone else ("ে", False)
    if b == "EH":
        # "-are" / "-air" / "-ear" (software, care, share, air)
        if next_b == "R" and (word.endswith("are") or word.endswith("air") or word.endswith("ear")):
            return ("এয়া", False) if standalone else (YA_PHALA_AA, False)
        return ("এ", False) if standalone else ("ে", False)

    if b == "AE":
        # British / South-Asian English loanword 'bath'/'ask' vowel before S/F/TH:
        #   class -> ক্লাস, pass/password -> পাস/পাসওয়ার্ড, fast -> ফাস্ট, master -> মাস্টার.
        # Keep ্যা before stops, nasals, affricates (cat -> ক্যাট, back -> ব্যাক, thanks -> থ্যাংকস).
        if not standalone and next_b == "S" and (
            word.endswith(("ass", "ast", "ask", "asp"))
            or word.startswith(("pass", "class", "last", "fast", "mast", "ask", "task", "mask", "cast", "vast"))
        ):
            return ("া", False)
        return ("অ্যা", False) if standalone else (YA_PHALA_AA, False)

    # --- Back / Rounded vowels ---
    if b == "UW":
        return ("উ", False) if standalone else ("ু", False)
    if b == "UH":
        return ("উ", False) if standalone else ("ু", False)
    if b == "OW":
        return ("ও", False) if standalone else ("ো", False)

    if b == "AO":
        # "au"/"aw"/"or"/"all" -> অ/ো depending on context; in Bangla loanwords:
        #   call/ball/talk/hall -> কল, বল, টক, হল (inherent 'অ')
        #   keyboard/port/sport/report/board/store/score/order -> ো (কিবোর্ড, পোর্ট, অর্ডার)
        if idx == 0:
            return ("অ", False)
        if next_b == "R":
            if "oar" in word or word.endswith(("ord", "ort", "ore", "orn", "orm", "ork", "orce", "ords", "orts")) or "port" in word:
                return ("ো", False) if not standalone else ("ও", False)
            if word.endswith("or") or "or" in word:
                return ("", True) if not standalone else ("অ", False)
            return ("া", False) if not standalone else ("আ", False)
        if next_b in {"L", "F", "K", "G", "T", "D", "S", "Z", "P", "B", "N", "M"}:
            return ("", True) if not standalone else ("অ", False)
        return ("ও", False) if standalone else ("ো", False)

    if b == "AA":
        # Disambiguate American English merger of /ɑː/ and /ɒ/:
        #   hospital/knowledge/doctor/college/online/block/psychology -> inherent/ো
        #   architecture/park/market/car/start/class/father -> আ/া
        if idx == 0:
            if word.startswith(("au", "aw", "o")):
                return ("অ", False)
            if word.startswith(("a", "e")):
                return ("আ", False)
            return ("অ", False)
        if next_b == "R":
            return ("া", False) if not standalone else ("আ", False)
        if word.startswith("a") and idx <= 1:
            return ("া", False) if not standalone else ("আ", False)
        # Check whether spelling near this syllable likely uses 'o' vs 'a'
        if _looks_like_o_vowel(word, idx, n):
            return ("", True) if not standalone else ("অ", False)
        return ("া", False) if not standalone else ("আ", False)

    # --- Central vowels ---
    if b == "AH":
        if is_final:
            # Final unstressed -a (data, camera, area, media, bangla, java)
            if word.endswith("a"):
                return ("আ", False) if standalone else ("া", False)
            return ("", True) if not standalone else ("অ", False)
        if s >= 1:
            # Stressed /ʌ/: bus -> বাস, study -> স্টাডি, love -> লাভ, public -> পাবলিক,
            # number -> নাম্বার, button -> বাটন, double -> ডাবল.
            # Exceptions spelled with 'o' like "other" -> আদার, "mother" -> মাদার,
            # "company" -> কোম্পানি (handled by override if needed).
            if prev_b == "W" and word.startswith(("wor", "wo")):
                return ("", True) if not standalone else ("অ", False)
            if word.endswith("one") or "one" in word[-4:] or word in {"from", "of"}:
                return ("", True) if not standalone else ("অ", False)
            return ("আ", False) if standalone else ("া", False)
        # Unstressed schwa AH0
        if standalone:
            if word.startswith(("a", "e")):
                return ("অ্যা", False) if word.startswith("a") else ("এ", False)
            if word.startswith("o"):
                return ("অ", False)
            if word.startswith("i"):
                return ("ই", False)
            return ("আ", False)
        # Medial AH0 before final L in -al/-le/-el: hospital -> হসপিটাল, local -> লোকাল,
        # normal -> নরমাল, global -> গ্লোবাল, table -> টেবিল.
        if next_b == "L" and idx + 2 == n:
            if word.endswith("al"):
                return ("া", False)
            if word.endswith(("el", "le")):
                return ("", True) if prev_b != "B" else ("", True)
        # Medial AH0 in -ology -> -োলজি (psychology -> সাইকোলজি, technology -> টেকনোলজি)
        if next_b == "JH" and word.endswith("ology"):
            return ("", True)
        if prev_b == "K" and next_b == "L" and "olog" in word:
            return ("ো", False)
        # "tele-" prefix loanwords (television -> টেলিভিশন, telephone -> টেলিফোন, telegram -> টেলিগ্রাম)
        if word.startswith("tele") and idx == 3 and prev_b == "L":
            return ("ি", False)
        # Medial AH0 in -i- (architecture -> আর্কিটেকচার, animal -> অ্যানিমাল,
        # policy -> পলিসি, university -> ইউনিভার্সিটি)
        if _looks_like_i_vowel(word, idx, n):
            return ("ি", False)
        # Medial AH0 in -et / -ed / -em / -en / -es / -el endings spelled with 'e'
        # (market -> মার্কেট, target -> টার্গেট, packet -> প্যাকেট, ticket -> টিকেট,
        # system -> সিস্টেম, problem -> প্রবলেম, project -> প্রজেক্ট).
        if next_b in {"T", "M", "D", "Z", "S", "V"} and _looks_like_e_vowel(word, idx, n):
            return ("ে", False)
        # Medial AH0 spelled with 'a' in open syllables (database -> ডেটাবেস,
        # metadata -> মেটাডেটা, manager -> ম্যানেজার, cinema -> সিনেমা).
        if _looks_like_a_vowel(word, idx, n):
            return ("া", False)
        if _looks_like_o_vowel(word, idx, n) and "olog" in word:
            return ("ো", False)
        return ("", True)

    if b == "ER":
        if is_final:
            # "-or" agent/technical loanwords -> র (doctor -> ডক্টর, editor -> এডিটর,
            # director -> ডিরেক্টর, monitor -> মনিটর, processor -> প্রসেসর).
            if word.endswith("or") and not word.endswith(("color", "door", "floor", "poor")):
                return ("অর", False) if standalone else ("র", False)
            return ("আর", False) if standalone else ("ার", False)
        # Before consonant: server -> সার্ভার, architecture/bird/work -> ার + reph.
        # Unstressed ER0 before N/M/L reads cleaner without reph (internet -> ইন্টারনেট).
        if next_b in CONSONANT_MAP and not (s == 0 and next_b in {"N", "M", "L"}):
            return ("আর" + HASANTA, False) if standalone else ("ার" + HASANTA, False)
        return ("আর", False) if standalone else ("ার", False)

    return ("", True)


def _looks_like_o_vowel(word: str, idx: int, total: int) -> bool:
    """Heuristic: check if the approximate orthographic window around phoneme idx uses 'o'."""
    if not word or total == 0:
        return False
    center = int(round((idx / max(total - 1, 1)) * max(len(word) - 1, 0)))
    lo = max(0, center - 2)
    hi = min(len(word), center + 3)
    window = word[lo:hi]
    if "a" in window and "o" not in window:
        return False
    return "o" in window or "au" in window or "aw" in window


def _looks_like_i_vowel(word: str, idx: int, total: int) -> bool:
    """Heuristic: detect unstressed schwas spelled with 'i' (e.g., architecture, policy)."""
    if not word or total == 0:
        return False
    center = int(round((idx / max(total - 1, 1)) * max(len(word) - 1, 0)))
    lo = max(0, center - 1)
    hi = min(len(word), center + 2)
    window = word[lo:hi]
    return "i" in window and not any(ch in window for ch in ("a", "o", "u"))


def _looks_like_e_vowel(word: str, idx: int, total: int) -> bool:
    """Heuristic: detect unstressed schwas spelled with 'e' (e.g., market, system, problem)."""
    if not word or total == 0:
        return False
    center = int(round((idx / max(total - 1, 1)) * max(len(word) - 1, 0)))
    lo = max(0, center - 1)
    hi = min(len(word), center + 2)
    window = word[lo:hi]
    return "e" in window and not any(ch in window for ch in ("a", "o", "u", "i"))


def _looks_like_a_vowel(word: str, idx: int, total: int) -> bool:
    """Heuristic: detect unstressed medial schwas spelled with 'a' (e.g., database, cinema)."""
    if not word or total == 0:
        return False
    center = int(round((idx / max(total - 1, 1)) * max(len(word) - 1, 0)))
    lo = max(0, center - 1)
    hi = min(len(word), center + 2)
    window = word[lo:hi]
    return "a" in window and not any(ch in window for ch in ("e", "i", "o", "u"))


def _should_join_consonants(c1: str, c2: str, *, at_start: bool, at_end: bool, word: str) -> bool:
    """Decide whether two adjacent consonants should join with hasanta (্)."""
    if c1 == "NG":
        # ং is already a combining nasal mark, never takes hasanta.
        return False
    if c1 == "R":
        # Medial/final r + consonant renders naturally as reph (র্C), except r+r.
        return (not at_start) and (c2 != "R")
    if c2 == "R" and c1 in MEDIAL_STOP_R:
        # Stop + r -> ro-fola (প্র, ট্র, ড্র, ক্র, গ্র, ব্র, ফ্র, থ্র)
        return True
    if at_start and c1 == "S" and c2 in INITIAL_S_CONJUNCTS:
        return True
    if at_start and c2 == "L" and c1 in MEDIAL_STOP_L:
        return True
    if (c1, c2) in MEDIAL_NASAL_HOMORGANIC:
        return True
    if c1 == "L" and c2 in {"T", "D", "M", "P", "K"} and at_end:
        return True
    if c1 == "S" and c2 in {"T", "K", "P"} and at_end:
        return True
    if (c1, c2) == ("K", "S"):
        return True
    if (c1, c2) == ("K", "T") and (at_end or "ct" in word):
        return True
    if (c1, c2) == ("F", "T") and at_end:
        return True
    if (c1, c2) == ("S", "T") and "st" in word:
        # Keep hospital-like -spi- open (হসপিটাল) while allowing station/system/master/post.
        return True
    if c1 in {"P", "B", "K", "G", "F"} and c2 == "L" and (at_start or (c1.lower() + "l") in word):
        return True
    if (c1, c2) in VALID_GENERAL_CONJUNCTS and at_end:
        return True
    return False


def arpabet_to_bangla(raw_phones: str | list[str], word: str = "") -> str:
    """Convert ARPAbet phonemes (with optional English word spelling hint) to Bengali."""
    phones = parse_arpabet(raw_phones)
    if not phones:
        return ""
    w = word.strip().lower()
    out: list[str] = []
    i = 0
    n = len(phones)
    after_vowel = True  # Word-start behaves like standalone vowel context.

    while i < n:
        rem = n - i
        bases = tuple(p.base for p in phones[i : i + 4])

        # --- High-frequency natural loanword suffix rules ---
        # -ology (AA1/AO1 L AH0 JH IY0) -> োলজি
        if rem == 5 and tuple(p.base for p in phones[i:]) == ("AA", "L", "AH", "JH", "IY") and w.endswith("ology"):
            out.append("োলজি" if not after_vowel else "ওলজি")
            break
        if rem == 5 and tuple(p.base for p in phones[i:]) == ("AO", "L", "AH", "JH", "IY") and w.endswith("ology"):
            out.append("োলজি" if not after_vowel else "ওলজি")
            break

        # -tion / -sion (SH/ZH AH0 N) -> শন
        if rem == 3 and bases[:3] in {("SH", "AH", "N"), ("ZH", "AH", "N")}:
            out.append("শন")
            break
        # -tions / -sions -> শনস
        if rem == 4 and bases[:4] in {("SH", "AH", "N", "Z"), ("ZH", "AH", "N", "Z")}:
            out.append("শনস")
            break

        # -ture (CH ER0) -> চার
        if rem == 2 and bases[:2] == ("CH", "ER") and w.endswith("ture"):
            out.append("চার")
            break
        # -tures (CH ER0 Z) -> চার্স
        if rem == 3 and bases[:3] == ("CH", "ER", "Z") and w.endswith("tures"):
            out.append("চার্স")
            break

        # -ment (M AH0 N T) -> মেন্ট
        if rem == 4 and bases[:4] == ("M", "AH", "N", "T") and w.endswith("ment"):
            out.append("মেন্ট")
            break

        # -ness (N AH0 S / N IH0 S) -> নেস
        if rem == 3 and bases[:3] in {("N", "AH", "S"), ("N", "IH", "S")} and w.endswith("ness"):
            out.append("নেস")
            break

        # -edge / -ege / -age (IH0/AH0/EH JH) -> েজ
        # (knowledge -> নলেজ, message -> মেসেজ, package -> প্যাকেজ, manage -> ম্যানেজ, image -> ইমেজ)
        if rem == 2 and bases[:2] in {("IH", "JH"), ("AH", "JH"), ("EH", "JH")} and w.endswith(("edge", "ege", "age")):
            out.append("েজ" if not after_vowel else "এজ")
            break

        # -ware (W EH R) -> ওয়্যার
        if rem == 3 and bases[:3] == ("W", "EH", "R") and w.endswith("ware"):
            out.append("ওয়্যার")
            break

        # -ier (IY ER0) -> িয়ার
        if rem == 2 and bases[:2] == ("IY", "ER"):
            out.append("িয়ার" if not after_vowel else "ইয়ার")
            break

        # -eer / -ear / -ier before R (consume BOTH vowel + R to avoid double র):
        # engineer -> এন্জিনিয়ার, career -> ক্যারিয়ার, clear -> ক্লিয়ার, year -> ইয়ার.
        if (
            i + 1 < n
            and phones[i].base in {"IH", "IY"}
            and phones[i + 1].base == "R"
            and (w.endswith(("eer", "ear", "ier")) or "eer" in w[-5:])
            and (i + 2 == n or phones[i + 2].base in {"Z", "S", "D", "T", "IH"})
        ):
            out.append("ইয়ার" if after_vowel else "িয়ার")
            after_vowel = False
            i += 2
            continue

        ph = phones[i]

        # --- Special glide sequences ---
        # C + Y + UW -> C + ি + উ (computer -> কম্পিউটার, music -> মিউজিক, view -> ভিউ)
        if ph.base == "Y" and i + 1 < n and phones[i + 1].base == "UW":
            if not after_vowel and i > 0:
                out.append("িউ")
            else:
                out.append("ইউ")
            after_vowel = True
            i += 2
            continue

        # Y glide
        if ph.base == "Y":
            if i == 0:
                out.append("ই")
                after_vowel = True
            elif i + 1 < n and phones[i + 1].is_vowel:
                if after_vowel:
                    out.append("য়")
                    after_vowel = False
                else:
                    # Consonant + y + vowel (e.g., canyon, yes-medial)
                    out.append(YA_PHALA)
                    after_vowel = False
            else:
                out.append("য়")
                after_vowel = False
            i += 1
            continue

        # W glide
        if ph.base == "W":
            if i == 0:
                if i + 1 < n and phones[i + 1].base in {"IH", "IY"}:
                    out.append("উ")
                elif i + 1 < n and phones[i + 1].base in {"EH", "EY", "AE"}:
                    out.append("ও")
                else:
                    out.append("ওয়")
                after_vowel = phones[i + 1].base in {"IH", "IY", "EH", "EY"} if i + 1 < n else True
                if i + 1 < n and phones[i + 1].base in {"EH", "EY", "AE"}:
                    out.append("য়")
                    after_vowel = False
            elif i > 0 and phones[i - 1].base in {"S", "T", "K", "D", "G"} and i + 1 < n and phones[i + 1].is_vowel:
                out.append("োয়" if not after_vowel else "ওয়")
                after_vowel = False
            else:
                out.append("ওয়")
                after_vowel = False
            i += 1
            continue

        # --- Vowels ---
        if ph.is_vowel:
            vtext, _is_inh = _vowel_form(
                ph,
                standalone=after_vowel,
                word=w,
                idx=i,
                phones=phones,
            )
            out.append(vtext)
            after_vowel = True
            i += 1
            continue

        # --- Consonants ---
        ch = CONSONANT_MAP.get(ph.base, "")
        if not ch:
            i += 1
            continue

        # Special rule: 'hospital' style medial S + P keeps open vowelless সপ (not স্প)
        out.append(ch)
        if i + 1 < n and not phones[i + 1].is_vowel and phones[i + 1].base in CONSONANT_MAP:
            nxt = phones[i + 1].base
            # Check if previous phoneme was a vowel (so c1 starts a medial/final cluster)
            prev_is_vowel = (i == 0) or phones[i - 1].is_vowel
            at_start = i == 0
            at_end = i + 2 == n
            if not (ph.base == "S" and nxt == "P" and not at_start and "spit" in w):
                if _should_join_consonants(ph.base, nxt, at_start=at_start, at_end=at_end, word=w):
                    # Avoid creating ugly triple clusters when we already emitted a hasanta.
                    if not (out and len(out) >= 2 and out[-2].endswith(HASANTA)):
                        # Allow S+T+R or M+P+L? Let S+T+R/M+P stay readable; skip 3-consonant pileup otherwise.
                        if prev_is_vowel or (ph.base in {"S", "M", "N"} and nxt in {"P", "T", "K"}):
                            out.append(HASANTA)
        # Word-final R after vowel or standalone vowel is fine as র.
        after_vowel = ph.base == "NG"
        i += 1

    result = "".join(out)
    # Clean up any accidental double hasantas or dangling trailing hasanta.
    result = result.replace(HASANTA + HASANTA, HASANTA)
    if result.endswith(HASANTA):
        result = result[:-1]
    return unicodedata.normalize("NFC", result)


def _self_test() -> None:
    samples = [
        ("prediction", "P R IH0 D IH1 K SH AH0 N"),
        ("psychology", "S AY0 K AA1 L AH0 JH IY0"),
        ("knowledge", "N AA1 L AH0 JH"),
        ("architecture", "AA1 R K AH0 T EH2 K CH ER0"),
        ("hospital", "HH AA1 S P IH0 T AH0 L"),
        ("computer", "K AH0 M P Y UW1 T ER0"),
        ("software", "S AO1 F T W EH2 R"),
        ("school", "S K UW1 L"),
        ("station", "S T EY1 SH AH0 N"),
        ("thanks", "TH AE1 NG K S"),
        ("market", "M AA1 R K AH0 T"),
        ("university", "Y UW2 N AH0 V ER1 S AH0 T IY0"),
        ("internet", "IH1 N T ER0 N EH2 T"),
        ("password", "P AE1 S W ER2 D"),
        ("database", "D EY1 T AH0 B EY2 S"),
        ("television", "T EH1 L AH0 V IH2 ZH AH0 N"),
    ]
    for word, arp in samples:
        print(f"{word:14s} -> {arpabet_to_bangla(arp, word)}")


if __name__ == "__main__":
    _self_test()
