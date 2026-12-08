import { invoke } from '@tauri-apps/api/core';
import { X } from 'lucide-react';
import { useEffect, useEffectEvent, useRef, useState } from 'react';

type Failure = 'discovery' | 'expired' | 'pairing' | 'connection';
type QrStatus =
    | { phase: 'waiting' | 'pairing' | 'connecting' }
    | { phase: 'connected'; serial: string }
    | { phase: 'failed'; reason: Failure };

type Props = {
    locale: string;
    customPath?: string;
    onClose: () => void;
    onConnected: (serial: string) => void;
};

export default function AndroidQrDialog({ locale, customPath, onClose, onConnected }: Props) {
    const dialog = useRef<HTMLDialogElement>(null);
    const complete = useEffectEvent(onConnected);
    const [attempt, setAttempt] = useState(0);
    const [qrPng, setQrPng] = useState('');
    const [status, setStatus] = useState<QrStatus>({ phase: 'waiting' });
    const zh = locale.startsWith('zh');
    const copy = (chinese: string, english: string) => zh ? chinese : english;

    useEffect(() => {
        const element = dialog.current;
        element?.showModal();
        return () => element?.close();
    }, []);

    useEffect(() => {
        let disposed = false;
        let sessionId: string | undefined;
        let timer: ReturnType<typeof setTimeout>;
        const stop = (id: string) => void invoke('adb_qr_stop', { id }).catch(() => {});
        const fail = () => {
            if (disposed) return;
            if (sessionId) stop(sessionId);
            setStatus({ phase: 'failed', reason: 'discovery' });
        };

        const refresh = async (id: string) => {
            try {
                const next = await invoke<QrStatus | null>('adb_qr_status', { id });
                if (disposed) return;
                if (!next) {
                    setStatus({ phase: 'failed', reason: 'expired' });
                } else if (next.phase === 'connected') {
                    complete(next.serial);
                } else {
                    setStatus(next);
                    if (next.phase !== 'failed') timer = setTimeout(() => void refresh(id), 600);
                }
            } catch {
                fail();
            }
        };

        const start = async () => {
            try {
                const session = await invoke<{ id: string; qrPng: string }>('adb_qr_start', { customPath });
                if (disposed) {
                    stop(session.id);
                    return;
                }
                sessionId = session.id;
                setQrPng(session.qrPng);
                void refresh(session.id);
            } catch {
                fail();
            }
        };
        timer = setTimeout(() => void start(), 0);
        return () => {
            disposed = true;
            clearTimeout(timer);
            if (sessionId) stop(sessionId);
        };
    }, [customPath, attempt]);

    const failureMessages: Record<Failure, string> = {
        discovery: copy('ADB 无法发现无线调试设备。请检查投屏引擎和局域网连接。', 'ADB could not discover wireless debugging devices. Check the mirroring engine and local network.'),
        expired: copy('二维码已过期，请刷新后重新扫描。', 'This QR code has expired. Refresh it and scan again.'),
        pairing: copy('配对失败。请刷新二维码，然后在手机上重新打开扫码配对。', 'Pairing failed. Refresh the QR code and reopen the scanner on your phone.'),
        connection: copy('手机已配对。请确认无线调试保持开启，再刷新设备列表或重新扫码。', 'The phone is paired. Keep Wireless debugging on and refresh the device list or scan again.'),
    };
    const messages = {
        waiting: qrPng ? copy('等待手机扫码 · 二维码有效期 2 分钟', 'Waiting for scan · QR code expires after 2 minutes')
            : copy('正在生成二维码…', 'Generating QR code…'),
        pairing: copy('正在与手机配对…', 'Pairing with your phone…'),
        connecting: copy('正在连接并准备投屏…', 'Connecting to start mirroring…'),
        connected: copy('已连接', 'Connected'),
    };

    return (
        <dialog ref={dialog} className="ml-qr-dialog" aria-labelledby="android-qr-title"
            aria-describedby="android-qr-instructions"
            onCancel={event => { event.preventDefault(); onClose(); }}>
            <div className="flex items-center justify-between gap-3">
                <h2 id="android-qr-title" className="text-lg font-bold">{copy('Android 扫码投屏', 'Scan to mirror Android')}</h2>
                <button type="button" className="ml-icon-button" onClick={onClose} aria-label={copy('关闭', 'Close')}>
                    <X size={18} aria-hidden="true" />
                </button>
            </div>
            <p id="android-qr-instructions" className="ml-muted text-sm leading-6 mt-3">
                {copy('手机与电脑连到同一局域网。在 Android 11 及以上版本打开「开发者选项 → 无线调试 → 使用二维码配对设备」。',
                    'Connect the phone and PC to the same local network. On Android 11 or later, open Developer options → Wireless debugging → Pair device with QR code.')}
            </p>
            {status.phase === 'waiting' && qrPng && (
                <img className="block w-56 max-w-full mx-auto my-4 [image-rendering:pixelated]"
                    src={qrPng} alt={copy('Android 无线调试配对二维码', 'Android wireless debugging pairing QR code')} />
            )}
            <p className="ml-muted text-sm text-center mt-4" role="status">
                {status.phase === 'failed' ? failureMessages[status.reason] : messages[status.phase]}
            </p>
            {status.phase === 'failed' && <button type="button" className="ml-secondary-action w-full mt-4"
                onClick={() => {
                    setQrPng('');
                    setStatus({ phase: 'waiting' });
                    setAttempt(current => current + 1);
                }}>
                {copy('刷新二维码', 'Refresh QR code')}
            </button>}
        </dialog>
    );
}
