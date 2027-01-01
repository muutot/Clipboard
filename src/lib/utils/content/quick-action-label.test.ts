import { beforeEach, describe, expect, it } from "vitest";
import { locale } from "#lib/i18n/index.ts";
import en from "../../i18n/locales/en";
import zhCN from "../../i18n/locales/zh-CN";
import zhTW from "../../i18n/locales/zh-TW";
import type { QuickAction } from "#lib/services/clipboard.ts";
import { quickActionLabel } from "./quick-action-label";

function action(overrides: Partial<QuickAction> & { payload: string }): QuickAction {
  return { label: "action", actionType: "open", ...overrides };
}

beforeEach(() => {
  locale.set("en");
});

describe("quickActionLabel", () => {
  it("localizes every quick action kind in English, Simplified Chinese and Traditional Chinese", () => {
    const cases = [
      {
        action: action({
          payload: "mailto:user@example.com",
          labelKind: "email",
          displayValue: "user@example.com",
        }),
        en: "Send email to user@example.com",
        zhCN: "发送邮件至 user@example.com",
        zhTW: "傳送電子郵件至 user@example.com",
      },
      {
        action: action({
          payload: "tel:13812345678",
          labelKind: "phone",
          displayValue: "138-1234-5678",
        }),
        en: "Call 138-1234-5678",
        zhCN: "拨打 138-1234-5678",
        zhTW: "撥打 138-1234-5678",
      },
      {
        action: action({
          payload: "https://example.com/docs",
          labelKind: "url",
          displayValue: "https://example.com/docs",
        }),
        en: "Open https://example.com/docs",
        zhCN: "打开 https://example.com/docs",
        zhTW: "開啟 https://example.com/docs",
      },
      {
        action: action({
          payload: "2024-01-15",
          actionType: "viewDate",
          labelKind: "date",
          displayValue: "2024-01-15",
        }),
        en: "View date 2024-01-15",
        zhCN: "查看日期 2024-01-15",
        zhTW: "檢視日期 2024-01-15",
      },
      {
        action: action({
          payload: "#ff4655",
          actionType: "copy",
          labelKind: "color",
          displayValue: "#ff4655",
        }),
        en: "Copy color #ff4655",
        zhCN: "复制颜色 #ff4655",
        zhTW: "複製顏色 #ff4655",
      },
      {
        action: action({
          payload: "$1,234.56",
          actionType: "copy",
          labelKind: "amount",
          displayValue: "$1,234.56",
        }),
        en: "Copy amount $1,234.56",
        zhCN: "复制金额 $1,234.56",
        zhTW: "複製金額 $1,234.56",
      },
      {
        action: action({
          payload: "192.168.1.1",
          actionType: "copy",
          labelKind: "ip",
          displayValue: "192.168.1.1",
        }),
        en: "Copy IP 192.168.1.1",
        zhCN: "复制 IP 192.168.1.1",
        zhTW: "複製 IP 192.168.1.1",
      },
      {
        action: action({
          payload: "123456",
          actionType: "copy",
          labelKind: "otp",
          displayValue: "123456",
        }),
        en: "Copy verification code 123456",
        zhCN: "复制验证码 123456",
        zhTW: "複製驗證碼 123456",
      },
    ];
    for (const entry of cases) {
      expect(quickActionLabel(entry.action, en)).toBe(entry.en);
      expect(quickActionLabel(entry.action, zhCN)).toBe(entry.zhCN);
      expect(quickActionLabel(entry.action, zhTW)).toBe(entry.zhTW);
    }
  });

  it("uses the active locale when no catalog is passed", () => {
    const email = action({
      payload: "mailto:user@example.com",
      labelKind: "email",
      displayValue: "user@example.com",
    });
    locale.set("zh-CN");
    expect(quickActionLabel(email)).toBe("发送邮件至 user@example.com");
    locale.set("zh-TW");
    expect(quickActionLabel(email)).toBe("傳送電子郵件至 user@example.com");
  });

  it("falls back to payload classification and strips mailto/tel schemes", () => {
    expect(quickActionLabel(action({ payload: "mailto:a@b.com" }), en)).toBe(
      "Send email to a@b.com",
    );
    expect(quickActionLabel(action({ payload: "tel:+123456" }), en)).toBe("Call +123456");
    expect(quickActionLabel(action({ payload: "rgb(255, 0, 0)", actionType: "copy" }), en)).toBe(
      "Copy color rgb(255, 0, 0)",
    );
    expect(quickActionLabel(action({ payload: "10.0.0.1", actionType: "copy" }), en)).toBe(
      "Copy IP 10.0.0.1",
    );
    expect(quickActionLabel(action({ payload: "€1.234,56", actionType: "copy" }), en)).toBe(
      "Copy amount €1.234,56",
    );
  });

  it("truncates long URL labels to 40 characters like the backend", () => {
    const longUrl = `https://example.com/${"a".repeat(60)}`;
    expect(quickActionLabel(action({ payload: longUrl, labelKind: "url" }), en)).toBe(
      `Open ${longUrl.slice(0, 40)}...`,
    );
  });
});
