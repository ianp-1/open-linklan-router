use linklan_types::ClientCategory;

pub(super) struct FingerprintRule {
    pub(super) needle: &'static str,
    pub(super) vendor: Option<&'static str>,
    pub(super) model: Option<&'static str>,
    pub(super) category: ClientCategory,
    pub(super) icon: &'static str,
}

pub(super) const FINGERPRINT_RULES: &[FingerprintRule] = &[
    FingerprintRule {
        needle: "iphone",
        vendor: Some("Apple"),
        model: None,
        category: ClientCategory::Phone,
        icon: "iphone",
    },
    FingerprintRule {
        needle: "ipad",
        vendor: Some("Apple"),
        model: None,
        category: ClientCategory::Tablet,
        icon: "ipad",
    },
    FingerprintRule {
        needle: "macbook",
        vendor: Some("Apple"),
        model: Some("MacBook"),
        category: ClientCategory::Laptop,
        icon: "macbook",
    },
    FingerprintRule {
        needle: "imac",
        vendor: Some("Apple"),
        model: Some("iMac"),
        category: ClientCategory::Laptop,
        icon: "desktop",
    },
    FingerprintRule {
        needle: "mac-mini",
        vendor: Some("Apple"),
        model: Some("Mac mini"),
        category: ClientCategory::Laptop,
        icon: "desktop",
    },
    FingerprintRule {
        needle: "macmini",
        vendor: Some("Apple"),
        model: Some("Mac mini"),
        category: ClientCategory::Laptop,
        icon: "desktop",
    },
    FingerprintRule {
        needle: "mac-studio",
        vendor: Some("Apple"),
        model: Some("Mac Studio"),
        category: ClientCategory::Laptop,
        icon: "desktop",
    },
    FingerprintRule {
        needle: "apple-watch",
        vendor: Some("Apple"),
        model: Some("Apple Watch"),
        category: ClientCategory::Unknown,
        icon: "apple-watch",
    },
    FingerprintRule {
        needle: "appletv",
        vendor: Some("Apple"),
        model: Some("Apple TV"),
        category: ClientCategory::Unknown,
        icon: "apple-tv",
    },
    FingerprintRule {
        needle: "apple-tv",
        vendor: Some("Apple"),
        model: Some("Apple TV"),
        category: ClientCategory::Unknown,
        icon: "apple-tv",
    },
    FingerprintRule {
        needle: "homepod",
        vendor: Some("Apple"),
        model: Some("HomePod"),
        category: ClientCategory::Unknown,
        icon: "homepod",
    },
    FingerprintRule {
        needle: "pixel",
        vendor: Some("Google"),
        model: None,
        category: ClientCategory::Phone,
        icon: "smartphone",
    },
    FingerprintRule {
        needle: "galaxy-tab",
        vendor: Some("Samsung"),
        model: None,
        category: ClientCategory::Tablet,
        icon: "tablet",
    },
    FingerprintRule {
        needle: "galaxytab",
        vendor: Some("Samsung"),
        model: None,
        category: ClientCategory::Tablet,
        icon: "tablet",
    },
    FingerprintRule {
        needle: "galaxy",
        vendor: Some("Samsung"),
        model: None,
        category: ClientCategory::Phone,
        icon: "smartphone",
    },
    FingerprintRule {
        needle: "oneplus",
        vendor: Some("OnePlus"),
        model: None,
        category: ClientCategory::Phone,
        icon: "smartphone",
    },
    FingerprintRule {
        needle: "android",
        vendor: None,
        model: None,
        category: ClientCategory::Phone,
        icon: "smartphone",
    },
    FingerprintRule {
        needle: "phone",
        vendor: None,
        model: None,
        category: ClientCategory::Phone,
        icon: "smartphone",
    },
    FingerprintRule {
        needle: "tablet",
        vendor: None,
        model: None,
        category: ClientCategory::Tablet,
        icon: "tablet",
    },
    FingerprintRule {
        needle: "watch",
        vendor: None,
        model: None,
        category: ClientCategory::Unknown,
        icon: "watch",
    },
    FingerprintRule {
        needle: "steamdeck",
        vendor: Some("Valve"),
        model: Some("Steam Deck"),
        category: ClientCategory::Unknown,
        icon: "console",
    },
    FingerprintRule {
        needle: "nintendo",
        vendor: Some("Nintendo"),
        model: Some("Switch"),
        category: ClientCategory::Unknown,
        icon: "console",
    },
    FingerprintRule {
        needle: "switch",
        vendor: Some("Nintendo"),
        model: Some("Switch"),
        category: ClientCategory::Unknown,
        icon: "console",
    },
    FingerprintRule {
        needle: "playstation",
        vendor: Some("Sony"),
        model: Some("PlayStation"),
        category: ClientCategory::Unknown,
        icon: "console",
    },
    FingerprintRule {
        needle: "ps5",
        vendor: Some("Sony"),
        model: Some("PlayStation 5"),
        category: ClientCategory::Unknown,
        icon: "console",
    },
    FingerprintRule {
        needle: "xbox",
        vendor: Some("Microsoft"),
        model: Some("Xbox"),
        category: ClientCategory::Unknown,
        icon: "console",
    },
    FingerprintRule {
        needle: "chromecast",
        vendor: Some("Google"),
        model: Some("Chromecast"),
        category: ClientCategory::Unknown,
        icon: "tv",
    },
    FingerprintRule {
        needle: "roku",
        vendor: Some("Roku"),
        model: None,
        category: ClientCategory::Unknown,
        icon: "tv",
    },
    FingerprintRule {
        needle: "smarttv",
        vendor: None,
        model: None,
        category: ClientCategory::Unknown,
        icon: "tv",
    },
    FingerprintRule {
        needle: "sonos",
        vendor: Some("Sonos"),
        model: None,
        category: ClientCategory::Unknown,
        icon: "speaker",
    },
    FingerprintRule {
        needle: "echo",
        vendor: Some("Amazon"),
        model: Some("Echo"),
        category: ClientCategory::Unknown,
        icon: "speaker",
    },
    FingerprintRule {
        needle: "raspberrypi",
        vendor: Some("Raspberry Pi"),
        model: Some("Raspberry Pi"),
        category: ClientCategory::Laptop,
        icon: "server",
    },
    FingerprintRule {
        needle: "synology",
        vendor: Some("Synology"),
        model: Some("NAS"),
        category: ClientCategory::Laptop,
        icon: "server",
    },
    FingerprintRule {
        needle: "qnap",
        vendor: Some("QNAP"),
        model: Some("NAS"),
        category: ClientCategory::Laptop,
        icon: "server",
    },
    FingerprintRule {
        needle: "esp32",
        vendor: Some("Espressif"),
        model: Some("ESP32"),
        category: ClientCategory::Unknown,
        icon: "iot",
    },
    FingerprintRule {
        needle: "esp-",
        vendor: Some("Espressif"),
        model: Some("ESP"),
        category: ClientCategory::Unknown,
        icon: "iot",
    },
    FingerprintRule {
        needle: "shelly",
        vendor: Some("Shelly"),
        model: None,
        category: ClientCategory::Unknown,
        icon: "iot",
    },
    FingerprintRule {
        needle: "printer",
        vendor: None,
        model: None,
        category: ClientCategory::Unknown,
        icon: "printer",
    },
    FingerprintRule {
        needle: "laserjet",
        vendor: Some("HP"),
        model: None,
        category: ClientCategory::Unknown,
        icon: "printer",
    },
    FingerprintRule {
        needle: "unifi",
        vendor: Some("Ubiquiti"),
        model: Some("UniFi"),
        category: ClientCategory::Unknown,
        icon: "router",
    },
    FingerprintRule {
        needle: "gl-inet",
        vendor: Some("GL.iNet"),
        model: None,
        category: ClientCategory::Unknown,
        icon: "router",
    },
    FingerprintRule {
        needle: "laptop",
        vendor: None,
        model: None,
        category: ClientCategory::Laptop,
        icon: "laptop",
    },
    FingerprintRule {
        needle: "thinkpad",
        vendor: Some("Lenovo"),
        model: Some("ThinkPad"),
        category: ClientCategory::Laptop,
        icon: "laptop",
    },
    FingerprintRule {
        needle: "workstation",
        vendor: None,
        model: None,
        category: ClientCategory::Laptop,
        icon: "laptop",
    },
    FingerprintRule {
        needle: "desktop",
        vendor: None,
        model: None,
        category: ClientCategory::Laptop,
        icon: "desktop",
    },
    FingerprintRule {
        needle: "usb",
        vendor: None,
        model: None,
        category: ClientCategory::Laptop,
        icon: "usb",
    },
];

pub fn decode_apple_model(code: &str) -> Option<(&'static str, ClientCategory, &'static str)> {
    let exact = match code {
        "iPhone18,1" => Some(("iPhone 17 Pro", ClientCategory::Phone, "iphone")),
        "iPhone18,2" => Some(("iPhone 17 Pro Max", ClientCategory::Phone, "iphone")),
        "iPhone17,1" => Some(("iPhone 16 Pro", ClientCategory::Phone, "iphone")),
        "iPhone17,2" => Some(("iPhone 16 Pro Max", ClientCategory::Phone, "iphone")),
        "iPhone17,3" => Some(("iPhone 16", ClientCategory::Phone, "iphone")),
        "iPhone17,4" => Some(("iPhone 16 Plus", ClientCategory::Phone, "iphone")),
        "iPhone16,1" => Some(("iPhone 15 Pro", ClientCategory::Phone, "iphone")),
        "iPhone16,2" => Some(("iPhone 15 Pro Max", ClientCategory::Phone, "iphone")),
        "iPhone15,4" => Some(("iPhone 15", ClientCategory::Phone, "iphone")),
        "iPhone15,5" => Some(("iPhone 15 Plus", ClientCategory::Phone, "iphone")),
        "iPhone15,2" => Some(("iPhone 14 Pro", ClientCategory::Phone, "iphone")),
        "iPhone15,3" => Some(("iPhone 14 Pro Max", ClientCategory::Phone, "iphone")),
        "iPhone14,7" => Some(("iPhone 14", ClientCategory::Phone, "iphone")),
        "iPhone14,8" => Some(("iPhone 14 Plus", ClientCategory::Phone, "iphone")),
        "iPhone14,2" => Some(("iPhone 13 Pro", ClientCategory::Phone, "iphone")),
        "iPhone14,3" => Some(("iPhone 13 Pro Max", ClientCategory::Phone, "iphone")),
        "iPhone14,5" => Some(("iPhone 13", ClientCategory::Phone, "iphone")),
        "Mac15,3" | "Mac15,6" | "Mac15,7" | "Mac15,8" | "Mac15,9" | "Mac15,10" | "Mac15,11"
        | "Mac16,1" | "Mac16,6" | "Mac16,7" | "Mac16,8" => {
            Some(("MacBook Pro", ClientCategory::Laptop, "macbook"))
        }
        "Mac14,2" | "Mac14,15" | "Mac15,12" | "Mac15,13" | "Mac16,12" | "Mac16,13" => {
            Some(("MacBook Air", ClientCategory::Laptop, "macbook"))
        }
        "Mac14,3" | "Mac14,12" | "Mac16,10" | "Mac16,11" => {
            Some(("Mac mini", ClientCategory::Laptop, "desktop"))
        }
        "Mac14,13" | "Mac14,14" => Some(("Mac Studio", ClientCategory::Laptop, "desktop")),
        _ => None,
    };
    if exact.is_some() {
        return exact;
    }
    if code.starts_with("iPhone") {
        Some(("iPhone", ClientCategory::Phone, "iphone"))
    } else if code.starts_with("iPad") {
        Some(("iPad", ClientCategory::Tablet, "ipad"))
    } else if code.starts_with("MacBookPro") {
        Some(("MacBook Pro", ClientCategory::Laptop, "macbook"))
    } else if code.starts_with("MacBookAir") {
        Some(("MacBook Air", ClientCategory::Laptop, "macbook"))
    } else if code.starts_with("MacBook") {
        Some(("MacBook", ClientCategory::Laptop, "macbook"))
    } else if code.starts_with("iMac") || code.starts_with("Macmini") || code.starts_with("MacPro")
    {
        Some(("Mac", ClientCategory::Laptop, "desktop"))
    } else if code.starts_with("Watch") {
        Some(("Apple Watch", ClientCategory::Unknown, "apple-watch"))
    } else if code.starts_with("AppleTV") {
        Some(("Apple TV", ClientCategory::Unknown, "apple-tv"))
    } else if code.starts_with("AudioAccessory") {
        Some(("HomePod", ClientCategory::Unknown, "homepod"))
    } else if code.starts_with("RealityDevice") {
        Some(("Apple Vision Pro", ClientCategory::Unknown, "device"))
    } else {
        None
    }
}

pub(super) fn match_vendor_category(vendor: &str) -> Option<(ClientCategory, &'static str)> {
    match vendor {
        "Nintendo" => Some((ClientCategory::Unknown, "console")),
        "Sony" => Some((ClientCategory::Unknown, "console")),
        "Sonos" | "Bose" | "Denon" => Some((ClientCategory::Unknown, "speaker")),
        "Roku" => Some((ClientCategory::Unknown, "tv")),
        "Synology" | "QNAP" | "Raspberry Pi" => Some((ClientCategory::Laptop, "server")),
        "Espressif" | "Philips Hue" | "Shelly" => Some((ClientCategory::Unknown, "iot")),
        "Brother" | "Canon" | "Epson" => Some((ClientCategory::Unknown, "printer")),
        "Ubiquiti" | "GL.iNet" | "TP-Link" | "Netgear" | "Linksys" => {
            Some((ClientCategory::Unknown, "router"))
        }
        _ => None,
    }
}
