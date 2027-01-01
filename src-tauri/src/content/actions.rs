use crate::content::ContentMarkers;

/// Stable action category used by the frontend to pick a localized label.
/// `label` stays the English compatibility label; `display_value` carries the
/// original matched text (for example phone formatting and the untruncated URL).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QuickActionLabelKind {
    Email,
    Phone,
    Url,
    Date,
    Color,
    Amount,
    Ip,
    Otp,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAction {
    pub label: String,
    pub action_type: String,
    pub payload: String,
    pub label_kind: QuickActionLabelKind,
    pub display_value: String,
}

pub fn detect_actions(markers: &ContentMarkers) -> Vec<QuickAction> {
    let mut actions = Vec::new();

    for email in &markers.emails {
        actions.push(QuickAction {
            label: format!("Send email to {}", email),
            action_type: "open".to_owned(),
            payload: format!("mailto:{}", email),
            label_kind: QuickActionLabelKind::Email,
            display_value: email.clone(),
        });
    }

    for phone in &markers.phone_numbers {
        let cleaned = phone
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == '+')
            .collect::<String>();
        actions.push(QuickAction {
            label: format!("Call {}", phone),
            action_type: "open".to_owned(),
            payload: format!("tel:{}", cleaned),
            label_kind: QuickActionLabelKind::Phone,
            display_value: phone.clone(),
        });
    }

    for url in &markers.urls {
        actions.push(QuickAction {
            label: format!("Open {}", truncate(url, 40)),
            action_type: "open".to_owned(),
            payload: url.clone(),
            label_kind: QuickActionLabelKind::Url,
            display_value: url.clone(),
        });
    }

    for date in &markers.date_values {
        actions.push(QuickAction {
            label: format!("View date {}", date),
            action_type: "viewDate".to_owned(),
            payload: date.clone(),
            label_kind: QuickActionLabelKind::Date,
            display_value: date.clone(),
        });
    }

    for code in &markers.verification_codes {
        actions.push(QuickAction {
            label: format!("Copy verification code {}", code),
            action_type: "copy".to_owned(),
            payload: code.clone(),
            label_kind: QuickActionLabelKind::Otp,
            display_value: code.clone(),
        });
    }

    for color in &markers.color_values {
        actions.push(QuickAction {
            label: format!("Copy color {}", color),
            action_type: "copy".to_owned(),
            payload: color.clone(),
            label_kind: QuickActionLabelKind::Color,
            display_value: color.clone(),
        });
    }

    for currency in &markers.currency_values {
        actions.push(QuickAction {
            label: format!("Copy amount {}", currency),
            action_type: "copy".to_owned(),
            payload: currency.clone(),
            label_kind: QuickActionLabelKind::Amount,
            display_value: currency.clone(),
        });
    }

    for ip in &markers.ip_addresses {
        actions.push(QuickAction {
            label: format!("Copy IP {}", ip),
            action_type: "copy".to_owned(),
            payload: ip.clone(),
            label_kind: QuickActionLabelKind::Ip,
            display_value: ip.clone(),
        });
    }

    actions
}

fn truncate(text: &str, max_len: usize) -> String {
    if text.len() <= max_len {
        text.to_owned()
    } else {
        let mut boundary = max_len;
        while boundary > 0 && !text.is_char_boundary(boundary) {
            boundary -= 1;
        }
        format!("{}...", &text[..boundary])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::detect_markers;

    #[test]
    fn detects_email_action() {
        let markers = detect_markers("contact user@example.com");
        let actions = detect_actions(&markers);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].action_type, "open");
        assert_eq!(actions[0].payload, "mailto:user@example.com");
        assert_eq!(actions[0].label_kind, QuickActionLabelKind::Email);
        assert_eq!(actions[0].display_value, "user@example.com");
    }

    #[test]
    fn serializes_label_metadata_in_camel_case() {
        let actions = detect_actions(&detect_markers("contact user@example.com"));
        let json = serde_json::to_value(&actions[0]).unwrap();
        assert_eq!(json["labelKind"], "email");
        assert_eq!(json["displayValue"], "user@example.com");
    }

    #[test]
    fn detects_phone_action() {
        let markers = detect_markers("call 138-1234-5678");
        let actions = detect_actions(&markers);
        assert!(!actions.is_empty());
        let phone = actions
            .iter()
            .find(|a| a.action_type == "open" && a.payload.starts_with("tel:"))
            .expect("phone action");
        assert_eq!(phone.label_kind, QuickActionLabelKind::Phone);
        assert_eq!(phone.display_value, "138-1234-5678");
    }

    #[test]
    fn detects_url_action() {
        let markers = detect_markers("visit https://example.com/page");
        let actions = detect_actions(&markers);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].payload, "https://example.com/page");
        assert_eq!(actions[0].label_kind, QuickActionLabelKind::Url);
        assert_eq!(actions[0].display_value, "https://example.com/page");
    }

    #[test]
    fn detects_color_action() {
        let markers = detect_markers("background: #ff4655");
        let actions = detect_actions(&markers);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].action_type, "copy");
        assert_eq!(actions[0].payload, "#ff4655");
        assert_eq!(actions[0].label_kind, QuickActionLabelKind::Color);
        assert_eq!(actions[0].display_value, "#ff4655");
    }

    #[test]
    fn detects_date_action_with_normalized_payload() {
        let markers = detect_markers("meeting on 2024/1/15");
        let actions = detect_actions(&markers);

        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].label, "View date 2024-01-15");
        assert_eq!(actions[0].action_type, "viewDate");
        assert_eq!(actions[0].payload, "2024-01-15");
        assert_eq!(actions[0].label_kind, QuickActionLabelKind::Date);
        assert_eq!(actions[0].display_value, "2024-01-15");
    }

    #[test]
    fn date_actions_stay_before_copy_actions() {
        let markers = detect_markers("user@example.com 2024-01-15 #ff4655");
        let actions = detect_actions(&markers);

        assert_eq!(
            actions
                .iter()
                .map(|action| action.action_type.as_str())
                .collect::<Vec<_>>(),
            vec!["open", "viewDate", "copy"]
        );
    }

    #[test]
    fn ambiguous_date_does_not_create_an_action() {
        let markers = detect_markers("deadline: 03/04/2024");
        let actions = detect_actions(&markers);

        assert!(markers.has_date);
        assert!(actions.is_empty());
    }

    #[test]
    fn detects_currency_action() {
        let markers = detect_markers("price: $1,234.56");
        let actions = detect_actions(&markers);
        assert!(!actions.is_empty());
        assert_eq!(actions[0].action_type, "copy");
    }

    #[test]
    fn currency_copy_payload_preserves_all_digits_and_separators() {
        for amount in [
            "$1234.56",
            "12345元",
            "USD 1234567.8901",
            "€1.234,56",
            "$1,234.56",
        ] {
            let actions = detect_actions(&detect_markers(&format!("amount: {amount}")));
            let amounts: Vec<_> = actions
                .iter()
                .filter(|action| action.label_kind == QuickActionLabelKind::Amount)
                .map(|action| (action.payload.as_str(), action.display_value.as_str()))
                .collect();
            assert_eq!(amounts, vec![(amount, amount)], "{amount}");
        }
    }

    #[test]
    fn detects_ip_action() {
        let markers = detect_markers("server at 192.168.1.1");
        let actions = detect_actions(&markers);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].action_type, "copy");
        assert_eq!(actions[0].payload, "192.168.1.1");
        assert_eq!(actions[0].label_kind, QuickActionLabelKind::Ip);
        assert_eq!(actions[0].display_value, "192.168.1.1");
    }

    #[test]
    fn css_color_actions_use_the_color_label_kind() {
        let actions = detect_actions(&detect_markers("background: rgb(255, 70, 85)"));
        assert!(actions.iter().any(|action| {
            action.label_kind == QuickActionLabelKind::Color
                && action.display_value == "rgb(255, 70, 85)"
        }));
    }

    #[test]
    fn detects_verification_code_copy_action() {
        let markers = detect_markers("Your verification code is 123456");
        let actions = detect_actions(&markers);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].label, "Copy verification code 123456");
        assert_eq!(actions[0].action_type, "copy");
        assert_eq!(actions[0].payload, "123456");
        assert_eq!(actions[0].label_kind, QuickActionLabelKind::Otp);
        assert_eq!(actions[0].display_value, "123456");
    }

    #[test]
    fn verification_code_action_serializes_as_otp_kind() {
        let actions = detect_actions(&detect_markers("验证码：G-123456"));
        assert_eq!(actions.len(), 1);
        let json = serde_json::to_value(&actions[0]).unwrap();
        assert_eq!(json["actionType"], "copy");
        assert_eq!(json["payload"], "G-123456");
        assert_eq!(json["labelKind"], "otp");
    }

    #[test]
    fn verification_code_actions_stay_before_other_copy_actions() {
        let markers = detect_markers("验证码：123456 颜色 #ff4655 金额 $12.00");
        let actions = detect_actions(&markers);
        let kinds: Vec<_> = actions.iter().map(|action| action.label_kind).collect();
        assert_eq!(kinds[0], QuickActionLabelKind::Otp);
        assert!(kinds.contains(&QuickActionLabelKind::Color));
        assert!(kinds.contains(&QuickActionLabelKind::Amount));
    }

    #[test]
    fn plain_text_returns_no_actions() {
        let markers = detect_markers("hello world");
        let actions = detect_actions(&markers);
        assert!(actions.is_empty());
    }

    #[test]
    fn truncate_does_not_split_multi_byte_characters() {
        assert_eq!(truncate("中文中文中文", 4), "中...");
        assert_eq!(truncate("中文中文中文", 6), "中文...");
    }

    #[test]
    fn truncate_keeps_short_text_unchanged() {
        let text = "short";
        assert_eq!(truncate(text, 5), "short");
    }
}
