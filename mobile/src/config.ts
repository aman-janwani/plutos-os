/** Debug builds may talk to a relay on this machine over ws://; release builds never do. */
export const ALLOW_LOCAL_WS: boolean = __DEV__;
