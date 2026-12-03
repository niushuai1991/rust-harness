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
