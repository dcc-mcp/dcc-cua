import { defineConfig } from "wxt";

const icons = {
  16: "icons/icon-16.png",
  32: "icons/icon-32.png",
  48: "icons/icon-48.png",
  128: "icons/icon-128.png",
};

export default defineConfig({
  manifest: ({ browser, mode }) => {
    const cdpFlavor = mode === "cdp" && browser !== "firefox";
    return {
      name: cdpFlavor ? "DCC-CUA Browser Provider (CDP Enhanced)" : "DCC-CUA Browser Provider",
      description: "Explicitly pair one browser tab with the project-owned DCC-CUA runtime",
      permissions: cdpFlavor
        ? ["activeTab", "nativeMessaging", "scripting", "storage", "debugger"]
        : ["activeTab", "nativeMessaging", "scripting", "storage"],
      optional_permissions: ["tabGroups", "tabs"],
      icons,
      action: { default_icon: icons },
      commands: {
        _execute_action: {
          suggested_key: {
            default: "Alt+Shift+P",
            mac: "Command+Shift+P",
          },
          description: "Pair the active tab with DCC-CUA",
        },
      },
      ...(browser === "firefox"
        ? {
            browser_specific_settings: {
              gecko: {
                id: "dcc-cua@dcc-mcp.org",
                strict_min_version: "140.0",
                data_collection_permissions: {
                  required: ["browsingActivity", "websiteContent", "websiteActivity"],
                },
              },
            },
          }
        : {
            optional_host_permissions: ["https://*/*", "http://*/*"],
          }),
    };
  },
  zip: {
    artifactTemplate: "dcc-cua-browser-extension-{{version}}-{{browser}}.zip",
    sourcesTemplate: "dcc-cua-browser-extension-{{version}}-sources.zip",
  },
});
