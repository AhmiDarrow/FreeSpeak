//! Word lists for the "silly code" a phone shows so a person can pair on a PC.
//!
//! A code is two clauses of five words: ADJECTIVE ANIMAL VERB ADJECTIVE FOOD.
//! Each word carries 8 bits, so every list has exactly 256 entries.

/// Adjectives that describe an animal or a food ("grumpy", "soggy", "shiny").
pub const ADJECTIVES: [&str; 256] = [
    "grumpy", "soggy", "shiny", "wobbly", "sparkly", "sleepy", "fluffy", "jolly",
    "bouncy", "squishy", "silly", "dizzy", "fuzzy", "giddy", "goofy", "happy",
    "hungry", "lazy", "lumpy", "messy", "nutty", "perky", "plump", "quirky",
    "rowdy", "sassy", "scruffy", "shaggy", "sneaky", "snappy", "speedy", "spicy",
    "spotty", "sticky", "stripy", "sunny", "sweet", "tasty", "tidy", "tiny",
    "toasty", "tricky", "twirly", "wiggly", "wild", "windy", "witty", "zany",
    "zesty", "bubbly", "breezy", "brave", "bright", "busy", "calm", "cheeky",
    "chilly", "chubby", "clever", "cosy", "crispy", "crunchy", "curly", "curious",
    "cuddly", "dainty", "dandy", "daring", "dreamy", "dusty", "eager", "fancy",
    "fizzy", "flashy", "fleecy", "fresh", "frosty", "funny", "gentle", "gooey",
    "glossy", "golden", "grand", "gleeful", "glowing", "hasty", "hearty", "honest",
    "humble", "icy", "jazzy", "jiggly", "jumpy", "kind", "lively", "lucky",
    "magic", "mellow", "merry", "mighty", "minty", "misty", "modest", "mossy",
    "muddy", "nifty", "nimble", "noisy", "peppy", "pretty", "proud", "polite",
    "puffy", "quick", "quiet", "rainy", "rapid", "rosy", "round", "rubbery",
    "salty", "shy", "silky", "sleek", "slow", "smooth", "snowy", "soft",
    "sour", "speckled", "splashy", "squeaky", "steady", "stormy", "stretchy", "sturdy",
    "super", "swirly", "swift", "tender", "thirsty", "thrifty", "ticklish", "tame",
    "tangy", "velvety", "warm", "wavy", "whirly", "wooden", "woolly", "yummy",
    "young", "zippy", "blue", "green", "pink", "purple", "red", "teal",
    "brown", "white", "silver", "rusty", "cheery", "chirpy", "clumsy", "cranky",
    "creamy", "crumbly", "dappled", "dozy", "droopy", "fluttery", "frilly", "frisky",
    "giant", "gummy", "hopeful", "jaunty", "leafy", "lanky", "loopy", "loud",
    "lovely", "mushy", "nippy", "oval", "peachy", "pointy", "plucky", "rickety",
    "roomy", "sandy", "scaly", "shimmery", "slippery", "smiley", "snuggly", "spongy",
    "squashy", "squiggly", "starry", "stubby", "swaying", "tall", "tangled", "twisty",
    "bashful", "bumpy", "chatty", "chewy", "cloudy", "dashing", "dewy", "dotty",
    "feisty", "fidgety", "floppy", "foggy", "freckly", "gawky", "gleaming", "grinning",
    "hilarious", "huggable", "inky", "jittery", "juicy", "kooky", "knobbly", "marvelous",
    "odd", "perfect", "pleasant", "powdery", "puzzled", "rumpled", "sizzling", "snazzy",
    "cheerful", "squirmy", "sudsy", "sugary", "sunlit", "swanky", "trusty", "upbeat",
    "vivid", "wacky", "whimsical", "wonky", "zigzag", "bonkers", "snoozy", "sparky",
];

/// Singular animals ("walrus", "penguin").
pub const ANIMALS: [&str; 256] = [
    "walrus", "penguin", "otter", "llama", "panda", "koala", "moose", "goat",
    "hippo", "zebra", "giraffe", "camel", "monkey", "donkey", "rabbit", "turtle",
    "squirrel", "hamster", "hedgehog", "beaver", "badger", "gopher", "ferret", "sloth",
    "lemur", "parrot", "toucan", "pelican", "flamingo", "ostrich", "duck", "goose",
    "chicken", "turkey", "peacock", "swan", "puffin", "owl", "robin", "sparrow",
    "finch", "canary", "pigeon", "seagull", "crow", "hen", "rooster", "chick",
    "frog", "toad", "newt", "gecko", "iguana", "lizard", "snail", "slug",
    "worm", "beetle", "ladybug", "cricket", "firefly", "butterfly", "moth", "bee",
    "dolphin", "whale", "crab", "lobster", "shrimp", "octopus", "squid", "jellyfish",
    "starfish", "clam", "goldfish", "trout", "minnow", "guppy", "seahorse", "manatee",
    "pony", "horse", "cow", "pig", "piglet", "lamb", "kitten", "puppy",
    "bunny", "calf", "foal", "mouse", "gerbil", "cat", "dog", "burro",
    "fox", "raccoon", "possum", "wombat", "kangaroo", "wallaby", "platypus", "emu",
    "kiwi", "yak", "bison", "buffalo", "gazelle", "reindeer", "elk", "deer",
    "chipmunk", "mole", "porcupine", "armadillo", "anteater", "meerkat", "capybara", "chinchilla",
    "alpaca", "narwhal", "tapir", "okapi", "aardvark", "dormouse", "marmot", "cheetah",
    "heron", "stork", "egret", "cockatoo", "budgie", "magpie", "bluebird", "woodpecker",
    "kingfisher", "cuckoo", "eagle", "dove", "lark", "wren", "macaw", "quail",
    "cardinal", "parakeet", "albatross", "cormorant", "mallard", "pheasant", "partridge", "starling",
    "blackbird", "jay", "hawk", "kestrel", "plover", "lapwing", "bunting", "oriole",
    "ant", "dragonfly", "cicada", "mantis", "bumblebee", "glowworm", "silkworm", "inchworm",
    "tadpole", "bullfrog", "pillbug", "stingray", "pufferfish", "angelfish", "clownfish", "catfish",
    "eel", "sunfish", "barnacle", "urchin", "anemone", "sturgeon", "herring", "sardine",
    "carp", "perch", "bass", "flounder", "haddock", "mackerel", "anchovy", "tortoise",
    "poodle", "beagle", "terrier", "spaniel", "collie", "husky", "whippet", "corgi",
    "labrador", "tabby", "ragdoll", "mutt", "ram", "stallion", "colt", "filly",
    "dragon", "unicorn", "dinosaur", "mammoth", "griffin", "phoenix", "pegasus", "mermaid",
    "yeti", "dodo", "gorilla", "baboon", "gibbon", "chimp", "marmoset", "mandrill",
    "salamander", "chameleon", "terrapin", "skink", "ermine", "hare", "lemming", "muskrat",
    "groundhog", "oryx", "impala", "eland", "kudu", "caribou", "vicuna", "coati",
    "numbat", "quokka", "bilby", "gnu", "mink", "stoat", "marten", "springbok",
    "dingo", "tamarin", "porpoise", "orca", "beluga", "sealion", "dugong", "raven",
];

/// Present tense, third person singular verbs that work before a food ("juggles", "licks", "sniffs").
pub const VERBS: [&str; 256] = [
    "juggles", "licks", "sniffs", "tickles", "nibbles", "hugs", "balances", "paints",
    "chases", "carries", "catches", "chews", "cooks", "counts", "cuddles", "tosses",
    "bakes", "bounces", "brushes", "bumps", "buries", "buys", "collects", "colors",
    "covers", "crushes", "decorates", "delivers", "digs", "dips", "drops", "dunks",
    "eats", "feeds", "finds", "flips", "folds", "follows", "fries", "gathers",
    "gives", "grabs", "grills", "guards", "hides", "holds", "hunts", "inspects",
    "jingles", "kicks", "kisses", "knits", "launches", "lifts", "loves", "mashes",
    "mixes", "munches", "nudges", "offers", "orders", "packs", "pats", "peels",
    "picks", "pinches", "plants", "pokes", "polishes", "pours", "pops", "praises",
    "presses", "pulls", "pushes", "rescues", "rubs", "samples", "saves", "scoops",
    "scrubs", "serves", "shakes", "shares", "shows", "slices", "smells", "smooshes",
    "snatches", "sorts", "spills", "splashes", "spoons", "sprinkles", "squeezes", "stacks",
    "stirs", "stores", "stuffs", "swaps", "sweeps", "swings", "tastes", "tidies",
    "trades", "trims", "twirls", "unwraps", "washes", "weighs", "whips", "whisks",
    "wraps", "admires", "adores", "arranges", "blends", "boils", "borrows", "bottles",
    "bundles", "butters", "chops", "carves", "claims", "cleans", "clutches", "combs",
    "cradles", "crumbles", "dices", "displays", "dusts", "empties", "enjoys", "examines",
    "fetches", "fills", "repairs", "flattens", "flings", "freezes", "frosts", "greets",
    "grinds", "grates", "hauls", "heats", "hoards", "toasts", "juices", "keeps",
    "layers", "loads", "lobs", "measures", "melts", "molds", "mops", "nabs",
    "names", "nuzzles", "opens", "passes", "pastes", "pitches", "plates", "pockets",
    "prepares", "pumps", "rakes", "reaches", "rinses", "roasts", "rocks", "rotates",
    "salutes", "scatters", "scrapes", "seasons", "sends", "shapes", "shifts", "shuffles",
    "sifts", "slides", "smears", "snips", "spreads", "sprays", "spins", "stamps",
    "steams", "stocks", "strains", "strokes", "stretches", "studies", "sweetens", "swirls",
    "tags", "taps", "thanks", "threads", "tilts", "tops", "traces", "tucks",
    "unpacks", "untangles", "unfolds", "unlocks", "uncovers", "vacuums", "visits", "waters",
    "waxes", "weaves", "wipes", "zips", "tends", "tracks", "treats", "twists",
    "adjusts", "assembles", "bends", "bonks", "boosts", "braids", "brews", "buffs",
    "cheers", "chucks", "clips", "coats", "coaxes", "cools", "copies", "crafts",
    "dabs", "dangles", "dazzles", "doodles", "dresses", "drizzles", "dyes", "fans",
    "flicks", "floats", "flavors", "fluffs", "frames", "gifts", "glazes", "glues",
];

/// Plural foods, or foods that are naturally uncountable ("waffles", "pickles", "noodles", "spaghetti").
pub const FOODS: [&str; 256] = [
    "waffles", "pickles", "noodles", "spaghetti", "pancakes", "muffins", "cookies", "cupcakes",
    "donuts", "pretzels", "popcorn", "biscuits", "crackers", "meatballs", "pizzas", "burgers",
    "tacos", "nachos", "burritos", "sandwiches", "pasta", "rice", "cereal", "oatmeal",
    "porridge", "pudding", "custard", "jelly", "yogurt", "cheese", "toffee", "fudge",
    "brownies", "pastries", "tarts", "pies", "scones", "crumpets", "bagels", "croissants",
    "cheesecake", "gumdrops", "lollipops", "candy", "chocolate", "caramel", "sherbet", "truffles",
    "apples", "bananas", "cherries", "grapes", "lemons", "limes", "mangoes", "melons",
    "peaches", "pears", "plums", "berries", "apricots", "figs", "coconuts", "oranges",
    "carrots", "potatoes", "tomatoes", "onions", "beans", "corn", "cucumbers", "pumpkins",
    "radishes", "turnips", "mushrooms", "olives", "broccoli", "celery", "lettuce", "spinach",
    "peppers", "zucchini", "cabbage", "kale", "leeks", "garlic", "ginger", "walnuts",
    "peanuts", "almonds", "cashews", "hazelnuts", "pecans", "chestnuts", "pistachios", "raisins",
    "eggs", "bacon", "sausages", "hotdogs", "meatloaf", "dumplings", "omelets", "crepes",
    "bread", "sourdough", "baguettes", "buns", "tortillas", "ravioli", "lasagna", "macaroni",
    "chowder", "stew", "gravy", "ketchup", "mustard", "salsa", "guacamole", "hummus",
    "pesto", "syrup", "honey", "jam", "marmalade", "relish", "sauce", "broth",
    "sundaes", "sorbet", "gelato", "popsicles", "milkshakes", "smoothies", "lemonade", "cocoa",
    "flapjacks", "fritters", "churros", "trifle", "strudel", "nougat", "licorice", "jellybeans",
    "cornflakes", "granola", "crisps", "chips", "fajitas", "kebabs", "falafel", "samosas",
    "sushi", "ramen", "curry", "risotto", "paella", "tempura", "couscous", "polenta",
    "tuna", "prawns", "scallops", "oysters", "steaks", "wings", "nuggets", "drumsticks",
    "stuffing", "casserole", "goulash", "paninis", "calzones", "flatbread", "cornbread", "shortbread",
    "gummies", "jujubes", "bonbons", "mints", "sultanas", "prunes", "dates", "lychees",
    "guavas", "papayas", "nectarines", "satsumas", "grapefruit", "watermelon", "rhubarb", "cantaloupe",
    "oats", "barley", "quinoa", "lentils", "chickpeas", "tofu", "asparagus", "artichokes",
    "avocados", "beetroot", "sprouts", "parsley", "basil", "cinnamon", "nutmeg", "vanilla",
    "sesame", "paprika", "oregano", "yams", "parsnips", "plantains", "gherkins", "capers",
    "croutons", "pikelets", "popovers", "cobbler", "pavlova", "brittle", "shortcake", "fruitcake",
    "milk", "tea", "soda", "slush", "eggnog", "hashbrowns", "cheddar", "mozzarella",
    "parmesan", "brie", "feta", "gouda", "cream", "ricotta", "salami", "pepperoni",
    "oatcakes", "teacakes", "turnovers", "toasties", "snacks", "goodies", "leftovers", "lunch",
    "dinner", "supper", "breakfast", "brunch", "feast", "picnic", "dessert", "appetizers",
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn all() -> Vec<&'static str> {
        [&ADJECTIVES[..], &ANIMALS[..], &VERBS[..], &FOODS[..]].concat()
    }

    #[test]
    fn each_list_has_256_entries() {
        assert_eq!(ADJECTIVES.len(), 256);
        assert_eq!(ANIMALS.len(), 256);
        assert_eq!(VERBS.len(), 256);
        assert_eq!(FOODS.len(), 256);
    }

    #[test]
    fn words_are_lowercase_ascii_3_to_10() {
        for w in all() {
            assert!((3..=10).contains(&w.len()), "bad length: {w}");
            assert!(w.bytes().all(|b| b.is_ascii_lowercase()), "bad chars: {w}");
        }
    }

    #[test]
    fn all_words_are_distinct() {
        let words = all();
        let set: HashSet<_> = words.iter().copied().collect();
        assert_eq!(set.len(), words.len(), "duplicate word across lists");
    }

    #[test]
    fn no_word_is_another_word_plus_s() {
        let words = all();
        let set: HashSet<_> = words.iter().copied().collect();
        for w in &words {
            let plural = format!("{w}s");
            assert!(!set.contains(plural.as_str()), "{w} and {plural} both present");
        }
    }
}
