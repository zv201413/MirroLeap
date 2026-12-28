import {useEffect, useState} from 'react';
import {invoke} from '@tauri-apps/api/core';
import {LoaderCircle, RefreshCw} from 'lucide-react';

type Pairing = {
    addresses: string[];
    address: string;
    url: string;
    qrPng: string;
    paired: boolean;
    mirror?: {phase: 'waiting' | 'starting' | 'ready' | 'failed'; name: string; error?: string | null};
};

export default function IosMirrorQr({locale}: {locale: string}) {
    const zh = locale.startsWith('zh');
    const copy = (cn: string, en: string) => zh ? cn : en;
    const [pairing, setPairing] = useState<Pairing | null>(null);
    const [addresses, setAddresses] = useState<string[]>([]);
    const [address, setAddress] = useState<string | null>(null);
    const [revision, setRevision] = useState(0);
    const [error, setError] = useState<string | null>(null);

    useEffect(() => {
        let active = true;
        let timer: ReturnType<typeof setTimeout>;
        let renew = revision > 0;
        const refresh = async () => {
            let delay = 1500;
            try {
                const next = await invoke<Pairing>('ios_mirror_pairing', {address, renew});
                renew = false;
                if (active) {
                    setPairing(next);
                    setAddresses(next.addresses);
                    setError(null);
                }
            } catch (e) {
                delay = 5000;
                if (active) {
                    setPairing(null);
                    setError(String(e));
                }
            }
            if (active) timer = setTimeout(() => void refresh(), delay);
        };
        void refresh();
        // Keep the backend session alive when visiting Settings or opening file
        // transfer, so a scanned phone and its receiver remain connected.
        return () => {active = false; clearTimeout(timer);};
    }, [address, revision]);

    const mirror = pairing?.mirror;
    const message = mirror?.phase === 'ready'
        ? copy(`在手机「控制中心 → 屏幕镜像」选择 ${mirror.name}。`,
            `In Control Center → Screen Mirroring, select ${mirror.name}.`)
        : mirror?.phase === 'starting'
            ? copy('正在启动 AirPlay 接收器…', 'Starting the AirPlay receiver…')
            : mirror?.phase === 'failed'
                ? copy('接收器启动失败，请刷新二维码重试。', 'Receiver failed to start. Refresh the QR code to retry.')
                : copy('用 iPhone / iPad 相机扫码，在 Safari 打开。', 'Scan with your iPhone / iPad camera and open in Safari.');

    return <div className="ml-ios-qr flex items-center gap-4 mt-3">
        {pairing ? <img src={pairing.qrPng} width={162} height={162}
            className="ml-ios-qr-image" alt={copy('iPhone / iPad 投屏二维码', 'iPhone / iPad mirroring QR code')}/>
            : <div className="ml-ios-qr-placeholder" role="status">
                {!error && <><LoaderCircle size={24} className="animate-spin" aria-hidden="true"/>
                    <span>{copy('正在生成二维码…', 'Preparing QR code…')}</span></>}
            </div>}
        <div className="min-w-0 flex-1 space-y-2 text-xs leading-5">
            <p className="ml-muted">{copy('让手机和电脑连接同一局域网，直接扫码投屏。',
                'Connect your phone and PC to the same local network, then scan to mirror.')}</p>
            {pairing && <p role="status">{message}</p>}
            {mirror?.phase === 'waiting' && <p className="ml-muted">{copy('扫码后按手机页面提示选择屏幕镜像接收器。',
                'After scanning, follow the phone page to select the Screen Mirroring receiver.')}</p>}
            {addresses.length > 1 && <div className="flex flex-wrap items-center gap-2">
                <label htmlFor="ios-mirror-address">{copy('电脑局域网地址', 'PC network address')}</label>
                <select id="ios-mirror-address" className="ml-select !w-auto" value={address ?? pairing?.address ?? addresses[0]}
                    onChange={event => {setPairing(null); setError(null); setAddress(event.target.value);}}>
                    {addresses.map(ip => <option key={ip} value={ip}>{ip}</option>)}
                </select>
            </div>}
            {(error || mirror?.error) && <p role="alert" className="break-words">{error || mirror?.error}</p>}
            <button type="button" className="ml-secondary-action px-3 inline-flex items-center gap-2"
                disabled={!pairing && !error} onClick={() => {setPairing(null); setError(null); setRevision(value => value + 1);}}>
                <RefreshCw size={14} aria-hidden="true"/>{copy('刷新二维码', 'Refresh QR code')}
            </button>
        </div>
    </div>;
}
