import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Check, X } from "lucide-react";

// 气泡提示：悬浮于顶栏下方居中，默认 5 秒自动消失。
// - 悬停暂停倒计时（JS 计时与底部进度线同步），移出后重新计满；
// - 点 × 立即进入 200ms 退场动画，动画结束后回调 onClose；
// - sequence 由调用方在每次提示时递增（含重复文案）：气泡重新计时并重放入场动画。
// onClose 存 ref：App 每 2 秒轮询会重渲染并传入新函数引用，
// 若把它放进计时器 effect 依赖，倒计时会被不断重置导致气泡永不消失。
export function NoticeBubble({
  message,
  sequence,
  onClose,
  duration = 5000,
}: {
  message: string;
  sequence: number;
  onClose: () => void;
  duration?: number;
}) {
  const [closing, setClosing] = useState(false);
  const [paused, setPaused] = useState(false);
  const [cycle, setCycle] = useState(0);
  const onCloseRef = useRef(onClose);
  useLayoutEffect(() => {
    onCloseRef.current = onClose;
  });
  // 新提示到达（sequence 变化）：退出退场态、恢复倒计时与进度线。
  useEffect(() => {
    setClosing(false);
    setPaused(false);
    setCycle(0);
  }, [sequence]);
  // 自动消失倒计时：悬停暂停，移出后重新计满；退场启动后不再计时。
  useEffect(() => {
    if (!message || closing || paused) return;
    const timer = setTimeout(() => setClosing(true), duration);
    return () => clearTimeout(timer);
  }, [message, sequence, duration, closing, paused]);
  // 退场动画（200ms）结束后真正移除。
  useEffect(() => {
    if (!closing) return;
    const timer = setTimeout(() => onCloseRef.current(), 200);
    return () => clearTimeout(timer);
  }, [closing]);
  if (!message) return null;
  return createPortal(
    <div
      key={sequence}
      role="status"
      className={`notice-bubble${closing ? " notice-bubble-out" : ""}${paused ? " notice-bubble-paused" : ""}`}
      onMouseEnter={() => setPaused(true)}
      onMouseLeave={() => {
        setPaused(false);
        setCycle((current) => current + 1); // 重启进度线，与重新计满的倒计时同步
      }}
    >
      <Check size={15} className="notice-bubble-icon" />
      <span className="notice-bubble-text">{message}</span>
      <button aria-label="关闭提示" onClick={() => setClosing(true)}>
        <X size={15} />
      </button>
      <i
        key={cycle}
        className="notice-bubble-progress"
        style={{ animationDuration: `${duration}ms` }}
      />
    </div>,
    document.body,
  );
}
