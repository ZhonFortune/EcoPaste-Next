import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { useMount } from "ahooks";
import { Button } from "antd";
import type { FC } from "react";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  type AppUpdateStatus,
  checkForUpdates,
  hideWindow,
  openExternalUrl,
} from "@/commands";
import { TAURI_EVENT } from "@/constants/events";
import { WINDOW_LABEL } from "@/constants/windows";
import { useTauriListen } from "@/hooks/useTauriListen";
import { log } from "@/utils/log";

type UpdateViewState = "checking" | "available" | "latest" | "error";

interface WindowVisibilityPayload {
  label: string;
  visible: boolean;
}

/**
 * 检查新版本并引导用户前往发行页面，不在应用内下载安装。
 */
const Update: FC = () => {
  const { t } = useTranslation("update");
  const [state, setState] = useState<UpdateViewState>("checking");
  const [status, setStatus] = useState<AppUpdateStatus | null>(null);
  const checkingRef = useRef(false);

  const checkUpdates = async () => {
    if (checkingRef.current) return;

    checkingRef.current = true;
    setState("checking");
    setStatus(null);

    try {
      const nextStatus = await checkForUpdates();
      setStatus(nextStatus);
      setState(nextStatus.update ? "available" : "latest");
    } catch (error) {
      log.warn("check for updates failed", error);
      setState("error");
    } finally {
      checkingRef.current = false;
    }
  };

  const closeWindow = async () => {
    await hideWindow(getCurrentWebviewWindow().label);
  };

  const openRelease = async () => {
    if (!status?.update) return;

    try {
      await openExternalUrl(status.update.releaseUrl);
    } catch (error) {
      log.warn("open update release failed", error);
    }
  };

  useMount(async () => {
    await checkUpdates();
  });

  useTauriListen<WindowVisibilityPayload>(
    TAURI_EVENT.WINDOW_VISIBILITY,
    (event) => {
      if (event.payload.label !== WINDOW_LABEL.UPDATE) return;
      if (!event.payload.visible) return;

      void checkUpdates();
    },
  );

  return (
    <div className="flex h-screen bg-ant-container text-ant-text">
      <main className="flex min-h-0 flex-1 flex-col px-7 pt-12 pb-5">
        <div className="flex items-start gap-5">
          <img
            alt=""
            className="size-14 shrink-0 rounded-3 object-contain shadow-sm"
            src="/logo.png"
          />

          <div className="min-w-0">
            <h1 className="m-0 font-semibold text-ant-text text-base leading-snug">
              {t(`status.${state}`)}
            </h1>
            <p className="mt-2 mb-0 text-ant-secondary text-sm leading-5">
              {t(`description.${state}`, {
                currentVersion: status?.currentVersion,
                version: status?.update?.version,
              })}
            </p>
          </div>
        </div>

        <footer className="mt-auto flex shrink-0 justify-end gap-3 pt-4">
          <Button onClick={closeWindow} shape="round">
            {t("actions.close")}
          </Button>
          {state === "available" ? (
            <Button onClick={openRelease} shape="round" type="primary">
              {t("actions.openRelease")}
            </Button>
          ) : null}
          {state === "error" ? (
            <Button onClick={checkUpdates} shape="round" type="primary">
              {t("actions.checkAgain")}
            </Button>
          ) : null}
        </footer>
      </main>
    </div>
  );
};

export default Update;
