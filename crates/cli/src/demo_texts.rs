//! Original short texts for the demo collection. Written for this repository;
//! distributed with test-only permission (see licenses/TEST-ONLY-PERMISSION.txt).

pub const LIGHTHOUSE_EN: &str = "The Lighthouse Keeper's Almanac\n\nJanuary. The lamp is cleaned at four. The sea is the colour of slate and the gulls sleep on the water like small boats. I write the weather in the book because the book is older than I am and will outlast me.\n\nFebruary. A ship passed at midnight without a name I could read. I kept the light for her as for any other. A light that chooses its ships is no light at all.\n\nMarch. The first warm wind. I opened every window in the tower and the old logbooks breathed. Somebody, a century ago, wrote in the margin: 'Keep the records dry and the glass clean, and the rest will follow.'\n";

pub const LIGHTHOUSE_EN_2: &str = "The Lighthouse Keeper's Almanac (second, revised edition)\n\nJanuary. The lamp is cleaned at four. The sea is the colour of slate and the gulls sleep on the water like small boats. I write the weather in the book because the book is older than I am and will outlast me.\n\nFebruary. A ship passed at midnight without a name I could read. I kept the light for her as for any other. A light that chooses its ships is no light at all.\n\nMarch. The first warm wind. I opened every window in the tower and the old logbooks breathed. Somebody, a century ago, wrote in the margin: 'Keep the records dry and the glass clean, and the rest will follow.'\n\nApril (added in this edition). The keeper who will replace me arrived today. I showed her where the spare wicks are, and the book, and the margin note. She copied it into her own notebook, which is how all good instructions survive.\n";

pub const LIGHTHOUSE_RO: &str = "Almanahul paznicului de far\n\nIanuarie. Lampa se curăță la ora patru. Marea are culoarea ardeziei, iar pescărușii dorm pe apă ca niște bărci mici. Scriu vremea în carte, pentru că cartea e mai veche decât mine și mă va depăși.\n\nFebruarie. O corabie a trecut la miezul nopții, fără un nume pe care să-l pot citi. Am ținut lumina aprinsă pentru ea ca pentru oricare alta. O lumină care își alege corăbiile nu este lumină.\n\nMartie. Primul vânt cald. Am deschis toate ferestrele turnului și vechile jurnale au respirat. Cineva, acum un secol, scrisese pe margine: „Ține registrele uscate și sticla curată, iar restul va urma.”\n";

pub const TARGU_JIU_RO: &str = "Drumul spre Târgu Jiu\n\nTrenul de dimineață oprește la fiecare haltă, ca și cum ar vrea să salute fiecare sat pe nume. Din fereastră se vede Jiul, când lat și liniștit, când îngust și grăbit printre pietre.\n\nLa Târgu Jiu, bunicul cobora întotdeauna primul, își scotea pălăria și spunea că un oraș se cunoaște după cum își păstrează parcurile. Noi mergeam pe aleea lungă, numărând băncile, până la poarta de piatră.\n\nAm păstrat biletul acelei călătorii între paginile unei cărți. Hârtia s-a îngălbenit, dar data se citește încă. Unele lucruri nu se pierd dacă le dai un loc.\n";

pub const TESATOAREA_RO: &str = "Ţesătoarea din Şiria\n\nÎn Şiria, ţesătoarea lucra la război până când se stingea lumina. Fiecare rând de fir era o zi, spunea ea, şi fiecare model o poveste pe care satul n-o mai scria nicăieri altundeva.\n\nCând a îmbătrânit, a învăţat-o pe nepoată să numere firele. „Nu te grăbi”, îi spunea, „greşeala de azi se vede peste o sută de ani.” Covoarele ei se păstrează şi astăzi, iar modelele au fost desenate pe hârtie, ca să nu se piardă.\n";

pub const GRAMMAR: [(&str, &[&str]); 3] = [
    (
        "Nouns for Things That Stay",
        &[
            "A cup, a key, a window that faces east: these are the nouns of a quiet life.",
            "We learn them before we learn to argue, and we keep them after we forget the arguments.",
        ],
    ),
    (
        "Verbs for Things That Move",
        &["To carry, to mend, to return. Some verbs are only true when someone else continues them.", "A library is a verb pretending to be a noun."],
    ),
    (
        "Small Punctuation",
        &["The comma is a place to breathe. The full stop is a door closing gently.", "Every careful reader is also a careful listener of pauses."],
    ),
];

pub const BEES: [&[&str]; 2] = [
    &[
        "Notes on Winter Bees",
        "",
        "In December the hive is quiet but not asleep. The bees",
        "gather in a cluster around the queen and shiver their",
        "wing muscles to keep the centre warm.",
        "",
        "The beekeeper's work in winter is mostly patience:",
        "keep the entrance clear of snow, do not open the hive,",
        "and listen. A steady hum means the colony is well.",
    ],
    &[
        "Notes on Winter Bees, page 2",
        "",
        "On the first mild day the bees take cleansing flights",
        "and the snow around the hive is speckled with them.",
        "",
        "Record the date. Over many years these small notes",
        "become a calendar of the climate that no single person",
        "could remember alone.",
    ],
];

pub const MILL_SCAN_LINES: [&str; 5] = ["REGISTER OF THE OLD MILL", "1887 MARCH 3", "GRAIN RECEIVED: 14 SACKS", "FLOUR DELIVERED: 9 SACKS", "MILLER: I. VOICU"];

pub const MILL_OCR: &str = "REG1STER OF THE OLD Mlll\n1887 MARCH 3\nGRA1N RECE1VED: l4 SACKS\nFL0UR DELIVERED: 9 SACK5\nMILLER: I. V0ICU\n";

pub const MILL_CORRECTED: &str = "REGISTER OF THE OLD MILL\n1887 MARCH 3\nGRAIN RECEIVED: 14 SACKS\nFLOUR DELIVERED: 9 SACKS\nMILLER: I. VOICU\n\n[Manual transcription checked against the page scan. Corrections: 'REG1STER', 'Mlll', 'GRA1N', 'RECE1VED', 'l4', 'FL0UR', 'SACK5', 'V0ICU'.]\n";
/// The demo's own text correction (`4eve ocr correct`): the page text without the transcriber's
/// remark, which belongs in the public correction note rather than on the page.
pub const MILL_PAGE_TEXT: &str = "REGISTER OF THE OLD MILL\n1887 MARCH 3\nGRAIN RECEIVED: 14 SACKS\nFLOUR DELIVERED: 9 SACKS\nMILLER: I. VOICU\n";

pub const ALPHABET: &str = "Αλφάβητο του λιμανιού / Alphabet of the Harbour\n\nΑ is for άγκυρα, the anchor, A is for anchor too: some words cross the sea and keep their shape.\n\nΒ is for βάρκα, the small boat that brings the bread at dawn.\n\nΓ is for γλάρος, the gull, who reads the harbour better than any of us.\n\nThis little alphabet was written for children who grow up between two languages and two scripts, so that neither page is a stranger.\n";

pub const ARCHIVIST: &str = "The Archivist's Garden\n\nThe archivist grew sage between the filing cabinets and said the smell kept the paper honest.\n";

pub const DELTA: &str = "Letters from the Delta\n\nDear M., the water rose again this week and the reeds stood up to their shoulders in it. The ferry runs twice a day now. I am sending you the pelican feather I promised.\n\nDear M., the fishermen say the delta is a library that rewrites itself every spring. I think they are right: every channel I mapped last year has moved a little.\n";

pub const CANTEC_TITLE: &str = "Ca\u{0302}ntec de leagăn pentru o bibliotecă";

pub const CANTEC: &str = "Cântec de leagăn pentru o bibliotecă\n\nDormiți, cărți, pe rafturi lungi,\ncu file calde și colțuri lungi;\nmâine vine alt cititor\nsă vă ia, încet, cu dor.\n\nDormiți, hărți și calendare,\nscrisori fără destinatare;\nce-ați păstrat nu se pierde,\ncât o mână vă dezmierde.\n";

pub const QUIET_ROOMS: &str = "Field Guide to Quiet Rooms\n\nA quiet room is recognised by its light, which arrives slowly, and by its chairs, which do not face a screen.\n\nNotes: reading rooms, waiting rooms, the back room of a pharmacy at closing time, a kitchen before anyone wakes.\n";

pub const QUIET_ROOMS_REPRINT: &str = "Field Guide to Quiet Rooms (reprint)\n\nA quiet room is recognised by its light, which arrives slowly, and by its chairs, which do not face a screen.\n\nNotes: reading rooms, waiting rooms, the back room of a pharmacy at closing time, a kitchen before anyone wakes, and a station platform after the last train.\n";

pub const WITHDRAWN_MAP: &str =
    "The Withdrawn Map\n\nA sketch map of a coastline, published in error with private annotations. This demo item is withdrawn in the second release.\n";
