import { useEffect, useState, type FormEvent } from "react";
import { Puzzle, RefreshCw, Trash2 } from "lucide-react";
import { command, desktop, errorText } from "./api";
import type { FilePluginInfo, FilePluginMarketEntry, FilePluginMarketplaceInfo } from "./types";

// 文件插件管理面板（设置页「文件插件」）：安装列表启停/卸载、市场添加更新移除
// 与市场条目浏览安装。所有操作经 file_plugin_* 桌面命令落到数据目录 plugins/，
// 与 CLI 的 harness plugin 子命令共享同一登记与缓存。
export function FilePluginsPanel() {
  const [plugins, setPlugins] = useState<FilePluginInfo[]>([]);
  const [markets, setMarkets] = useState<FilePluginMarketplaceInfo[]>([]);
  const [source, setSource] = useState("");
  const [entries, setEntries] = useState<Record<string, FilePluginMarketEntry[]>>({});
  const [openMarket, setOpenMarket] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");

  async function load() {
    setPlugins(await command<FilePluginInfo[]>("file_plugin_list"));
    setMarkets(await command<FilePluginMarketplaceInfo[]>("file_plugin_market_list"));
  }
  useEffect(() => {
    if (!desktop()) return;
    load().catch((e) => setError(errorText(e)));
  }, []);

  async function run(action: () => Promise<void>, done: string) {
    setBusy(true);
    setError("");
    setStatus("");
    try {
      await action();
      await load();
      if (done) setStatus(done);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  async function addMarket(event: FormEvent) {
    event.preventDefault();
    const value = source.trim();
    if (!value) return;
    await run(async () => {
      const name = await command<string>("file_plugin_market_add", { source: value });
      setSource("");
      setStatus(`市场 ${name} 已添加。`);
    }, "");
  }

  async function toggleEntries(market: string) {
    if (openMarket === market) {
      setOpenMarket("");
      return;
    }
    setOpenMarket(market);
    if (!entries[market]) {
      const rows = await command<FilePluginMarketEntry[]>("file_plugin_market_entries", {
        market,
      }).catch(() => []);
      setEntries((old) => ({ ...old, [market]: rows }));
    }
  }

  const canUse = desktop();
  return (
    <section className="file-plugins-panel" aria-label="文件插件">
      <h3>已安装插件</h3>
      {!plugins.length && <p className="muted">还没有安装的文件插件。</p>}
      <div className="settings-example-list">
        {plugins.map((plugin) => (
          <article key={plugin.id} className="settings-example-item">
            <span className="settings-example-icon">
              <Puzzle size={16} />
            </span>
            <span className="settings-example-copy">
              <strong>{plugin.id}</strong>
              <small>
                v{plugin.version}
                {plugin.description ? ` · ${plugin.description}` : ""}
              </small>
            </span>
            <label className="file-plugin-toggle">
              <input
                type="checkbox"
                checked={plugin.enabled === true}
                disabled={busy || !canUse}
                onChange={(e) =>
                  run(
                    () =>
                      command("file_plugin_set_enabled", {
                        spec: plugin.id,
                        enabled: e.target.checked,
                      }),
                    e.target.checked
                      ? `已启用 ${plugin.id}，下一回合起生效。`
                      : `已禁用 ${plugin.id}。`,
                  )
                }
              />
              {plugin.enabled === true ? "已启用" : plugin.enabled === false ? "已禁用" : "未启用"}
            </label>
            <button
              type="button"
              className="settings-manage-button"
              disabled={busy || !canUse}
              onClick={() =>
                run(
                  () => command("file_plugin_uninstall", { spec: plugin.id }),
                  `已卸载 ${plugin.id}。`,
                )
              }
            >
              <Trash2 size={13} />
              卸载
            </button>
          </article>
        ))}
      </div>
      <p className="muted">
        启用的插件向会话注入技能、斜杠命令（<code>插件名:命令名</code>）与 MCP 服务器，
        下一回合起生效；与 CLI <code>harness plugin</code> 共用同一份安装登记。
      </p>

      <h3>插件市场</h3>
      <form className="settings-form" onSubmit={addMarket}>
        <label>
          市场来源
          <input
            value={source}
            onChange={(e) => setSource(e.target.value)}
            placeholder="本地目录、git 地址或 owner/repo"
            disabled={busy || !canUse}
          />
        </label>
        <button className="primary" disabled={busy || !source.trim() || !canUse}>
          {busy ? "处理中…" : "添加市场"}
        </button>
      </form>
      {!markets.length && <p className="muted">还没有登记的市场。</p>}
      <div className="settings-example-list">
        {markets.map((market) => (
          <article key={market.name} className="settings-example-item">
            <span className="settings-example-icon">
              <Puzzle size={16} />
            </span>
            <span className="settings-example-copy">
              <strong>{market.name}</strong>
              <small>{market.sourceLabel}</small>
            </span>
            <button
              type="button"
              className="settings-manage-button"
              disabled={busy || !canUse}
              onClick={() =>
                run(
                  () => command("file_plugin_market_update", { name: market.name }),
                  `已更新市场 ${market.name}。`,
                )
              }
            >
              <RefreshCw size={13} />
              更新
            </button>
            <button
              type="button"
              className="settings-manage-button"
              disabled={busy || !canUse}
              onClick={() => void toggleEntries(market.name)}
            >
              {openMarket === market.name ? "收起" : "浏览"}
            </button>
            <button
              type="button"
              className="settings-manage-button"
              disabled={busy || !canUse}
              onClick={() =>
                run(
                  () => command("file_plugin_market_remove", { name: market.name }),
                  `已移除市场 ${market.name}。`,
                )
              }
            >
              <Trash2 size={13} />
              移除
            </button>
          </article>
        ))}
      </div>
      {openMarket && (
        <div className="settings-example-list" aria-label={`市场条目：${openMarket}`}>
          {(entries[openMarket] ?? []).map((entry) => (
            <article key={entry.name} className="settings-example-item">
              <span className="settings-example-copy">
                <strong>{entry.name}</strong>
                <small>
                  {entry.description ?? "（无描述）"}
                  {` · ${entry.sourceLabel}`}
                </small>
              </span>
              {entry.installed ? (
                <span className="settings-example-badge">
                  已安装{entry.installedVersion ? ` v${entry.installedVersion}` : ""}
                </span>
              ) : (
                <button
                  type="button"
                  className="settings-manage-button"
                  disabled={busy || !canUse}
                  onClick={() =>
                    run(
                      () =>
                        command("file_plugin_install", {
                          spec: `${entry.name}@${openMarket}`,
                        }),
                      `已安装 ${entry.name}@${openMarket} 并启用。`,
                    )
                  }
                >
                  安装
                </button>
              )}
            </article>
          ))}
          {openMarket && !(entries[openMarket] ?? []).length && (
            <p className="muted">市场清单为空或读取失败。</p>
          )}
        </div>
      )}
      {error && (
        <p role="alert" className="inline-error">
          {error}
        </p>
      )}
      {status && (
        <p role="status" className="success">
          {status}
        </p>
      )}
    </section>
  );
}
