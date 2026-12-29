// 模型能力仅供参考；运行时仅对「支持图片输入」的模型随消息原生携带图片。
export function visionLabel(value: boolean | null | undefined): string {
  return value === true ? "支持图片输入" : value === false ? "不支持图片输入" : "图片输入能力未知";
}
export function VisionBadge({ value }: { value: boolean | null | undefined }) {
  return (
    <span className="chip" title="模型能力参考；仅「支持图片输入」的模型会随消息原生携带图片">
      {visionLabel(value)}
    </span>
  );
}

export type InputCapabilities = {
  vision?: boolean | null;
  video?: boolean | null;
};

/// 输入模态标记：只显示已确认支持的模态，未知与不支持都不显示。
export function CapabilityBadges({ vision, video }: InputCapabilities) {
  const labels = [vision === true ? "图片" : null, video === true ? "视频" : null].filter(
    (label): label is string => label !== null,
  );
  if (!labels.length) return null;
  return (
    <span className="cap-badges" title="模型能力参考；标记的模态可随消息原生携带">
      {labels.map((label) => (
        <span key={label} className="cap-badge">
          {label}
        </span>
      ))}
    </span>
  );
}

/// 设置页文案：完整描述图片与视频两种输入模态的已确认状态。
export function capabilityLabel({ vision, video }: InputCapabilities): string {
  const parts = [vision === true ? "图片" : null, video === true ? "视频" : null].filter(
    (label): label is string => label !== null,
  );
  if (parts.length) return `支持${parts.join("、")}输入`;
  if (vision === false && video === false) return "不支持图片与视频输入";
  if (vision === false) return "不支持图片输入；视频能力未知";
  if (video === false) return "图片能力未知；不支持视频输入";
  return "图片与视频能力未知";
}
