import { useState, useEffect, useCallback, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";

interface Selection {
  startX: number;
  startY: number;
  endX: number;
  endY: number;
}

function RegionOverlay() {
  const [preview, setPreview] = useState<string | null>(null);
  const [selection, setSelection] = useState<Selection | null>(null);
  const [dragging, setDragging] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    invoke<string>("get_region_preview").then(setPreview).catch(() => {
      invoke("cancel_region_capture");
    });
  }, []);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        invoke("cancel_region_capture");
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, []);

  const handleMouseDown = useCallback((e: React.MouseEvent) => {
    setDragging(true);
    setSelection({
      startX: e.clientX,
      startY: e.clientY,
      endX: e.clientX,
      endY: e.clientY,
    });
  }, []);

  const handleMouseMove = useCallback(
    (e: React.MouseEvent) => {
      if (!dragging || !selection) return;
      setSelection((prev) =>
        prev ? { ...prev, endX: e.clientX, endY: e.clientY } : null
      );
    },
    [dragging, selection]
  );

  const handleMouseUp = useCallback(() => {
    if (!dragging || !selection) return;
    setDragging(false);

    const x = Math.min(selection.startX, selection.endX);
    const y = Math.min(selection.startY, selection.endY);
    const width = Math.abs(selection.endX - selection.startX);
    const height = Math.abs(selection.endY - selection.startY);

    if (width < 5 || height < 5) {
      setSelection(null);
      return;
    }

    invoke("finish_region_capture", {
      region: { x, y, width, height },
    }).catch((e) => {
      console.error("Region capture failed:", e);
      invoke("cancel_region_capture");
    });
  }, [dragging, selection]);

  const rect = selection
    ? {
        left: Math.min(selection.startX, selection.endX),
        top: Math.min(selection.startY, selection.endY),
        width: Math.abs(selection.endX - selection.startX),
        height: Math.abs(selection.endY - selection.startY),
      }
    : null;

  return (
    <div
      ref={containerRef}
      onMouseDown={handleMouseDown}
      onMouseMove={handleMouseMove}
      onMouseUp={handleMouseUp}
      style={{
        position: "fixed",
        inset: 0,
        cursor: "crosshair",
        userSelect: "none",
        overflow: "hidden",
      }}
    >
      {preview && (
        <img
          src={preview}
          alt=""
          draggable={false}
          style={{
            position: "absolute",
            inset: 0,
            width: "100%",
            height: "100%",
            objectFit: "cover",
            pointerEvents: "none",
          }}
        />
      )}

      <div
        style={{
          position: "absolute",
          inset: 0,
          backgroundColor: "rgba(0, 0, 0, 0.4)",
          pointerEvents: "none",
        }}
      />

      {rect && rect.width > 0 && rect.height > 0 && (
        <>
          <div
            style={{
              position: "absolute",
              left: rect.left,
              top: rect.top,
              width: rect.width,
              height: rect.height,
              border: "2px solid #22d3ee",
              backgroundColor: "transparent",
              boxShadow: "0 0 0 9999px rgba(0, 0, 0, 0.4)",
              pointerEvents: "none",
              zIndex: 10,
            }}
          />
          <div
            style={{
              position: "absolute",
              left: rect.left,
              top: rect.top - 24,
              color: "#22d3ee",
              fontSize: 12,
              fontFamily: "monospace",
              backgroundColor: "rgba(0, 0, 0, 0.7)",
              padding: "2px 6px",
              borderRadius: 3,
              pointerEvents: "none",
              zIndex: 11,
            }}
          >
            {Math.round(rect.width)} × {Math.round(rect.height)}
          </div>
        </>
      )}

      {!selection && (
        <div
          style={{
            position: "absolute",
            top: "50%",
            left: "50%",
            transform: "translate(-50%, -50%)",
            color: "rgba(255, 255, 255, 0.7)",
            fontSize: 16,
            fontFamily: "system-ui, sans-serif",
            textAlign: "center",
            pointerEvents: "none",
            zIndex: 20,
          }}
        >
          <div>Drag to select a region</div>
          <div style={{ fontSize: 12, marginTop: 4, opacity: 0.6 }}>
            Press Esc to cancel
          </div>
        </div>
      )}
    </div>
  );
}

export default RegionOverlay;
