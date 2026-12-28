import {act, fireEvent, render, screen, waitFor} from '@testing-library/react';
import {afterEach, beforeEach, describe, expect, it, vi} from 'vitest';
import IosMirrorQr from '../IosMirrorQr';
import IosReceiverPanel from '../IosReceiverPanel';

const {invokeMock} = vi.hoisted(() => ({invokeMock: vi.fn()}));
vi.mock('@tauri-apps/api/core', () => ({invoke: invokeMock}));
const pairing = {
    addresses: ['192.168.1.10', '192.168.2.10'], address: '192.168.1.10',
    url: 'http://192.168.1.10:1234/#token', qrPng: 'data:image/png;base64,qr', paired: false,
    mirror: {phase: 'waiting', name: 'MirroLeap-ABC123'},
};

describe('iOS homepage QR code', () => {
    beforeEach(() => invokeMock.mockReset().mockResolvedValue(pairing));
    afterEach(() => vi.useRealTimers());

    it('automatically shows the Linux QR code without opening a window or starting AirPlay', async () => {
        invokeMock.mockImplementation(async (name: string) => name === 'ios_airplay_status'
            ? {supported: false, fileTransferSupported: true, qrMirroringSupported: true} : pairing);
        render(<IosReceiverPanel locale="zh-CN"/>);
        expect(await screen.findByRole('img', {name: 'iPhone / iPad 投屏二维码'})).toHaveAttribute('src', pairing.qrPng);
        expect(screen.getByRole('status')).toHaveTextContent('用 iPhone / iPad 相机扫码');
        expect(invokeMock).toHaveBeenCalledWith('ios_mirror_pairing', {address: null, renew: false});
        expect(invokeMock).not.toHaveBeenCalledWith('ios_files_open', expect.anything());
        expect(invokeMock).not.toHaveBeenCalledWith('ios_airplay_start');
        fireEvent.click(screen.getByRole('button', {name: '文件传输'}));
        expect(invokeMock).toHaveBeenCalledWith('ios_files_open');
    });

    it('polls the same session and shows the receiver name once the phone scans', async () => {
        vi.useFakeTimers();
        const {unmount} = render(<IosMirrorQr locale="zh-CN"/>);
        await act(async () => {});
        const image = screen.getByRole('img');
        invokeMock.mockResolvedValue({...pairing, paired: true, mirror: {...pairing.mirror, phase: 'ready'}});
        await act(async () => {await vi.advanceTimersByTimeAsync(1500);});
        expect(screen.getByRole('status')).toHaveTextContent('控制中心 → 屏幕镜像');
        expect(screen.getByRole('status')).toHaveTextContent('MirroLeap-ABC123');
        expect(screen.getByRole('img')).toBe(image);
        expect(invokeMock.mock.calls).toEqual([
            ['ios_mirror_pairing', {address: null, renew: false}],
            ['ios_mirror_pairing', {address: null, renew: false}],
        ]);
        unmount();
        await act(async () => {await vi.advanceTimersByTimeAsync(10000);});
        expect(invokeMock).toHaveBeenCalledTimes(2);
    });

    it('regenerates the code for a selected network and supports explicit refresh', async () => {
        render(<IosMirrorQr locale="zh-CN"/>);
        await screen.findByRole('img');
        invokeMock.mockResolvedValue({...pairing, address: '192.168.2.10', qrPng: 'data:image/png;base64,new'});
        fireEvent.change(screen.getByRole('combobox'), {target: {value: '192.168.2.10'}});
        await waitFor(() => expect(screen.getByRole('img')).toHaveAttribute('src', 'data:image/png;base64,new'));
        expect(invokeMock).toHaveBeenLastCalledWith('ios_mirror_pairing', {address: '192.168.2.10', renew: false});
        fireEvent.click(screen.getByRole('button', {name: '刷新二维码'}));
        await waitFor(() => expect(invokeMock).toHaveBeenLastCalledWith('ios_mirror_pairing', {address: '192.168.2.10', renew: true}));
    });

    it('shows missing-network or receiver errors and recovers when retried', async () => {
        invokeMock.mockRejectedValueOnce('No local IPv4 address is available.');
        render(<IosMirrorQr locale="en"/>);
        expect(await screen.findByRole('alert')).toHaveTextContent('No local IPv4');
        expect(screen.queryByRole('img')).not.toBeInTheDocument();
        fireEvent.click(screen.getByRole('button', {name: 'Refresh QR code'}));
        expect(await screen.findByRole('img')).toHaveAttribute('src', pairing.qrPng);
        expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    });
});
