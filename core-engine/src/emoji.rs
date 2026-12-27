//! Offline curated emoji dictionary mapped to English & Banglish keywords.
//!
//! UX rule:
//! - Explicit `:keyword` prefix (e.g., `:hasi`, `:smile`, `:love`) ranks matching emojis #1.
//! - Normal word typing (no `:`) never lets an emoji steal #1; at most one exact match
//!   is placed in the last candidate slot when `emoji_suggestions` is enabled.

use std::collections::HashSet;

pub struct EmojiEntry {
    pub glyph: &'static str,
    pub keywords: &'static [&'static str],
}

/// Curated set of ~130 everyday emojis with English and Banglish keywords.
pub const EMOJIS: &[EmojiEntry] = &[
    // Faces & emotions
    EmojiEntry { glyph: "😊", keywords: &["smile", "hasi", "happy", "khushi", "blush"] },
    EmojiEntry { glyph: "😂", keywords: &["laugh", "haha", "lol", "funny", "moja"] },
    EmojiEntry { glyph: "🤣", keywords: &["rofl", "hahaha", "hilarious"] },
    EmojiEntry { glyph: "😁", keywords: &["grin", "cheesy", "khush"] },
    EmojiEntry { glyph: "😄", keywords: &["cheerful", "joy", "anondo"] },
    EmojiEntry { glyph: "😍", keywords: &["hearteyes", "crush", "sundor", "wow"] },
    EmojiEntry { glyph: "🥰", keywords: &["adore", "affection", "ador", "sweet"] },
    EmojiEntry { glyph: "😘", keywords: &["kiss", "chumu", "muah"] },
    EmojiEntry { glyph: "😎", keywords: &["cool", "swag", "boss", "hero"] },
    EmojiEntry { glyph: "😉", keywords: &["wink", "ishara"] },
    EmojiEntry { glyph: "🤔", keywords: &["think", "thinking", "bhabna", "hmm", "chinta"] },
    EmojiEntry { glyph: "🤗", keywords: &["hug", "joriye", "welcome"] },
    EmojiEntry { glyph: "🥳", keywords: &["party", "celebrate", "utsob", "congrats", "birthday"] },
    EmojiEntry { glyph: "🤩", keywords: &["starstruck", "amazing", "awesome", "darun"] },
    EmojiEntry { glyph: "😌", keywords: &["relief", "peace", "shanti", "calm"] },
    EmojiEntry { glyph: "😇", keywords: &["angel", "innocent", "bhalo", "valo"] },
    EmojiEntry { glyph: "😅", keywords: &["sweat", "nervous", "oops", "uff"] },
    EmojiEntry { glyph: "🙃", keywords: &["silly", "upside", "pagol"] },
    EmojiEntry { glyph: "😐", keywords: &["neutral", "meh", "hm"] },
    EmojiEntry { glyph: "🙄", keywords: &["eyeroll", "annoyed", "birokto"] },
    EmojiEntry { glyph: "😴", keywords: &["sleep", "sleepy", "ghum", "tired"] },
    EmojiEntry { glyph: "🥱", keywords: &["yawn", "boring", "klanto"] },
    EmojiEntry { glyph: "😢", keywords: &["sad", "kosto", "dukho", "cry", "monkharap"] },
    EmojiEntry { glyph: "😭", keywords: &["sobbing", "kanna", "tears", "crying"] },
    EmojiEntry { glyph: "😔", keywords: &["disappointed", "down", "mon", "sorry"] },
    EmojiEntry { glyph: "😞", keywords: &["upset", "hurt", "betha"] },
    EmojiEntry { glyph: "😡", keywords: &["angry", "rage", "rag", "gussa", "mad"] },
    EmojiEntry { glyph: "😤", keywords: &["frustrated", "huff", "furious"] },
    EmojiEntry { glyph: "😱", keywords: &["shock", "scared", "bhoy", "omg"] },
    EmojiEntry { glyph: "😨", keywords: &["fear", "afraid", "darr", "panic"] },
    EmojiEntry { glyph: "😮", keywords: &["surprise", "obak", "oh"] },
    EmojiEntry { glyph: "🤯", keywords: &["mindblown", "shocked", "crazy"] },
    EmojiEntry { glyph: "🤒", keywords: &["sick", "fever", "jwor", "ill"] },
    EmojiEntry { glyph: "🤢", keywords: &["nausea", "gross", "bomi"] },
    EmojiEntry { glyph: "🥺", keywords: &["please", "pls", "plz", "cute", "pleading"] },
    EmojiEntry { glyph: "🤫", keywords: &["shh", "secret", "chup", "quiet"] },
    EmojiEntry { glyph: "🤭", keywords: &["oops", "giggle", "lajja"] },
    EmojiEntry { glyph: "🤪", keywords: &["goofy", "wild", "masti"] },
    EmojiEntry { glyph: "😏", keywords: &["smirk", "sly"] },
    EmojiEntry { glyph: "😬", keywords: &["awkward", "grimace", "eek"] },
    EmojiEntry { glyph: "😵", keywords: &["dizzy", "dead", "overwhelmed"] },
    // Hearts & affection
    EmojiEntry { glyph: "❤️", keywords: &["love", "bhalobasha", "valobasha", "heart", "valobashi", "prem"] },
    EmojiEntry { glyph: "💙", keywords: &["blueheart", "nil"] },
    EmojiEntry { glyph: "💚", keywords: &["greenheart", "sobuj"] },
    EmojiEntry { glyph: "💛", keywords: &["yellowheart", "holud"] },
    EmojiEntry { glyph: "💔", keywords: &["broken", "heartbreak", "bhanga", "biraho"] },
    EmojiEntry { glyph: "💕", keywords: &["hearts", "romance", "ador"] },
    EmojiEntry { glyph: "💖", keywords: &["sparkleheart", "shine"] },
    // Hands & gestures
    EmojiEntry { glyph: "👍", keywords: &["ok", "okay", "thik", "thumbsup", "like", "yes", "ha", "hae", "good"] },
    EmojiEntry { glyph: "👎", keywords: &["dislike", "bad", "kharap", "no", "na"] },
    EmojiEntry { glyph: "🙏", keywords: &["pray", "salam", "namaste", "nomoshkar", "thanks", "dhonnobad", "dua", "mafi"] },
    EmojiEntry { glyph: "👏", keywords: &["clap", "tali", "bravo", "applause", "shabash"] },
    EmojiEntry { glyph: "🙌", keywords: &["hooray", "praise", "yay", "alhamdulillah"] },
    EmojiEntry { glyph: "🤝", keywords: &["handshake", "deal", "bondhu", "agree"] },
    EmojiEntry { glyph: "✌️", keywords: &["peace", "victory", "joy", "chill"] },
    EmojiEntry { glyph: "👌", keywords: &["perfect", "nice", "super", "bhalo"] },
    EmojiEntry { glyph: "💪", keywords: &["strong", "power", "shokti", "gym", "muscle"] },
    EmojiEntry { glyph: "👋", keywords: &["hi", "hello", "bye", "biday", "wave", "hey"] },
    EmojiEntry { glyph: "🤞", keywords: &["luck", "wish", "asha", "hope"] },
    EmojiEntry { glyph: "🫶", keywords: &["lovehands", "support", "care"] },
    EmojiEntry { glyph: "☝️", keywords: &["point", "one", "ek"] },
    EmojiEntry { glyph: "✍️", keywords: &["write", "writing", "lekha", "note"] },
    // Symbols & status
    EmojiEntry { glyph: "🔥", keywords: &["fire", "agun", "hot", "lit", "best"] },
    EmojiEntry { glyph: "⭐", keywords: &["star", "tara", "rating"] },
    EmojiEntry { glyph: "✨", keywords: &["sparkle", "magic", "jhilmil", "clean"] },
    EmojiEntry { glyph: "💯", keywords: &["100", "hundred", "perfect", "sotti"] },
    EmojiEntry { glyph: "✅", keywords: &["check", "done", "complete", "right", "sothik"] },
    EmojiEntry { glyph: "❌", keywords: &["cross", "wrong", "bhul", "vul", "cancel", "error"] },
    EmojiEntry { glyph: "⚠️", keywords: &["warn", "warning", "alert", "sotorko"] },
    EmojiEntry { glyph: "❓", keywords: &["question", "ki", "proshno", "why", "keno"] },
    EmojiEntry { glyph: "❗", keywords: &["important", "urgent", "dorkar"] },
    EmojiEntry { glyph: "💡", keywords: &["idea", "bulb", "tip", "bhabna"] },
    EmojiEntry { glyph: "🎉", keywords: &["tada", "congratulations", "shuvo", "festival"] },
    EmojiEntry { glyph: "🎁", keywords: &["gift", "upohar", "present"] },
    EmojiEntry { glyph: "🏆", keywords: &["trophy", "win", "winner", "champion", "khela"] },
    EmojiEntry { glyph: "🎯", keywords: &["target", "goal", "focus"] },
    EmojiEntry { glyph: "🚀", keywords: &["rocket", "launch", "fast", "druto", "taratari"] },
    EmojiEntry { glyph: "⚡", keywords: &["lightning", "speed", "flash", "bijli"] },
    EmojiEntry { glyph: "💥", keywords: &["boom", "bang", "blast"] },
    EmojiEntry { glyph: "🎵", keywords: &["music", "gan", "song"] },
    EmojiEntry { glyph: "🔔", keywords: &["bell", "notify", "notification", "ghonta"] },
    EmojiEntry { glyph: "🔒", keywords: &["lock", "secure", "security", "password"] },
    EmojiEntry { glyph: "🔑", keywords: &["key", "chabi", "access"] },
    // Tech & work
    EmojiEntry { glyph: "📱", keywords: &["phone", "mobile", "smartphone", "call"] },
    EmojiEntry { glyph: "💻", keywords: &["laptop", "computer", "pc", "code", "coding", "software"] },
    EmojiEntry { glyph: "🖥️", keywords: &["desktop", "monitor", "screen"] },
    EmojiEntry { glyph: "⌨️", keywords: &["keyboard", "typing", "type"] },
    EmojiEntry { glyph: "🌐", keywords: &["internet", "web", "website", "global", "world"] },
    EmojiEntry { glyph: "📧", keywords: &["email", "mail", "message", "msg"] },
    EmojiEntry { glyph: "📁", keywords: &["folder", "file", "dir"] },
    EmojiEntry { glyph: "📄", keywords: &["doc", "document", "page", "pdf"] },
    EmojiEntry { glyph: "📝", keywords: &["memo", "list", "khata", "homework"] },
    EmojiEntry { glyph: "📚", keywords: &["book", "books", "boi", "study", "pora"] },
    EmojiEntry { glyph: "🏫", keywords: &["school", "college", "university", "class"] },
    EmojiEntry { glyph: "💼", keywords: &["office", "work", "kaj", "job", "business"] },
    EmojiEntry { glyph: "💰", keywords: &["money", "taka", "cash", "salary", "price", "dam"] },
    EmojiEntry { glyph: "⏰", keywords: &["time", "somoy", "alarm", "clock", "ghori"] },
    EmojiEntry { glyph: "📅", keywords: &["calendar", "date", "tarikh", "aj", "kal"] },
    EmojiEntry { glyph: "📷", keywords: &["camera", "photo", "chobi", "pic"] },
    EmojiEntry { glyph: "🎥", keywords: &["video", "movie", "cinema", "film"] },
    EmojiEntry { glyph: "🏠", keywords: &["home", "bari", "basa", "ghor", "house"] },
    EmojiEntry { glyph: "🏥", keywords: &["hospital", "doctor", "medicine", "osudh"] },
    EmojiEntry { glyph: "🚗", keywords: &["car", "gari", "drive", "road", "rasta"] },
    EmojiEntry { glyph: "🚌", keywords: &["bus", "travel", "journey"] },
    EmojiEntry { glyph: "✈️", keywords: &["plane", "flight", "airport", "trip"] },
    EmojiEntry { glyph: "🇧🇩", keywords: &["bangladesh", "bd", "bangla", "dhaka"] },
    EmojiEntry { glyph: "🇮🇳", keywords: &["india", "kolkata"] },
    // Nature & weather
    EmojiEntry { glyph: "☀️", keywords: &["sun", "surjo", "sunny", "roddur", "sokal", "morning"] },
    EmojiEntry { glyph: "🌙", keywords: &["moon", "chad", "chand", "rat", "night", "eid"] },
    EmojiEntry { glyph: "🌧️", keywords: &["rain", "brishti", "bristi", "monsoon"] },
    EmojiEntry { glyph: "☁️", keywords: &["cloud", "megh", "cloudy"] },
    EmojiEntry { glyph: "🌈", keywords: &["rainbow", "rongdhonu"] },
    EmojiEntry { glyph: "🌸", keywords: &["flower", "ful", "rose", "blossom"] },
    EmojiEntry { glyph: "🌹", keywords: &["golap", "redrose"] },
    EmojiEntry { glyph: "🌳", keywords: &["tree", "gach", "forest", "nature"] },
    EmojiEntry { glyph: "🌊", keywords: &["wave", "sea", "samudra", "nodi", "water", "pani", "jol"] },
    // Food & drink
    EmojiEntry { glyph: "🍚", keywords: &["rice", "bhat", "vat", "lunch", "dinner"] },
    EmojiEntry { glyph: "🍵", keywords: &["tea", "cha", "chai", "green"] },
    EmojiEntry { glyph: "☕", keywords: &["coffee", "kofi", "cafe"] },
    EmojiEntry { glyph: "🍔", keywords: &["burger", "food", "khabar", "hungry", "khida"] },
    EmojiEntry { glyph: "🍕", keywords: &["pizza", "snack"] },
    EmojiEntry { glyph: "🍰", keywords: &["cake", "sweet", "mishti", "dessert"] },
    EmojiEntry { glyph: "🍎", keywords: &["apple", "fruit", "fol"] },
    EmojiEntry { glyph: "🥭", keywords: &["mango", "aam"] },
    EmojiEntry { glyph: "🐟", keywords: &["fish", "mach", "ilish"] },
    EmojiEntry { glyph: "🥚", keywords: &["egg", "dim"] },
    EmojiEntry { glyph: "🥛", keywords: &["milk", "dudh"] },
    // Sports & life
    EmojiEntry { glyph: "⚽", keywords: &["football", "soccer", "goal"] },
    EmojiEntry { glyph: "🏏", keywords: &["cricket", "match", "bat"] },
    EmojiEntry { glyph: "🎮", keywords: &["game", "gaming", "play"] },
    EmojiEntry { glyph: "👑", keywords: &["king", "queen", "crown", "raja"] },
    EmojiEntry { glyph: "🤲", keywords: &["monajat", "blessing"] },
    EmojiEntry { glyph: "🕊️", keywords: &["bird", "pakhi", "dove"] },
    EmojiEntry { glyph: "😺", keywords: &["cat", "biral", "meow"] },
    EmojiEntry { glyph: "🐶", keywords: &["dog", "kukur", "puppy"] },
];

/// Search emojis matching a `:keyword` query (exact matches first, then prefix matches).
pub fn search_emoji_prefix(query: &str, limit: usize) -> Vec<&'static str> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() || limit == 0 {
        return Vec::new();
    }

    let mut exact = Vec::new();
    let mut prefix = Vec::new();
    let mut seen = HashSet::new();

    for entry in EMOJIS {
        if entry.keywords.iter().any(|&kw| kw == q) {
            if seen.insert(entry.glyph) {
                exact.push(entry.glyph);
            }
        } else if entry.keywords.iter().any(|&kw| kw.starts_with(&q)) && seen.insert(entry.glyph) {
            prefix.push(entry.glyph);
        }
    }

    exact.extend(prefix);
    exact.truncate(limit);
    exact
}

/// Return at most one exact-keyword emoji match for non-intrusive normal typing.
pub fn match_emoji_exact(word: &str) -> Option<&'static str> {
    let q = word.trim().to_ascii_lowercase();
    if q.len() < 2 {
        return None;
    }
    EMOJIS
        .iter()
        .find(|entry| entry.keywords.iter().any(|&kw| kw == q))
        .map(|entry| entry.glyph)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colon_emoji_search_and_exact_hint() {
        let hasi = search_emoji_prefix("hasi", 5);
        assert_eq!(hasi.first().copied(), Some("😊"));
        let love = search_emoji_prefix("bhalobasha", 5);
        assert_eq!(love.first().copied(), Some("❤️"));
        let smi = search_emoji_prefix("smi", 5);
        assert!(smi.contains(&"😊"));
        assert_eq!(match_emoji_exact("hasi"), Some("😊"));
        assert_eq!(match_emoji_exact("nonexistentword"), None);
    }
}
