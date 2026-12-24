// Protocol check for the Mellow FLY-USB-LCD7 (DEAD:00A0).
// Handshakes, reads brightness, then streams an animated JPEG test pattern.
// Build: clang -O2 -fobjc-arc -o flyprobe flyprobe.m -framework Foundation -framework IOKit \
//        -framework CoreGraphics -framework VideoToolbox -framework CoreMedia -framework CoreVideo
// Run:   ./flyprobe [seconds]     (0 = handshake only)
#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <VideoToolbox/VideoToolbox.h>
#import <IOKit/IOKitLib.h>
#import <IOKit/IOCFPlugIn.h>
#import <IOKit/usb/IOUSBLib.h>

#pragma pack(push, 1)
typedef struct { uint32_t magic; uint16_t version, size; } Hdr;
typedef struct { Hdr h; uint32_t deviceCodecs, reserved; } Caps;                      // req 0 IN
typedef struct { Hdr h; uint32_t hostCodecs; uint8_t codec, pad[3]; } Select;         // req 1 OUT
typedef struct {
    uint16_t version, chipId;
    uint8_t codec, quality, pixelFormat, lz4;
    uint16_t modeCount, width, height, fps;
    uint8_t edid[0x80];
    uint8_t unknown90; uint32_t maxJpeg; uint8_t unknown95[11];
} Params;                                                                             // 0xA0 bytes
typedef struct { Hdr h; uint32_t status, deviceCodecs, hostCodecs; uint8_t codec, pad[3]; Params p; } Reply; // req 2 IN
typedef struct { Hdr h; uint8_t platform, pad[3]; char version1[96], version2[96], encoder[48]; } HostInfo;  // req 3 OUT
typedef struct { Hdr h; uint16_t type, state; uint32_t unknown; int32_t a, b, min, max; } Setting;           // req 4 IN
typedef struct { uint32_t magic, length; uint16_t seq; uint8_t codec, quality, pixelFormat, lz4; uint16_t crc; uint32_t magic2; } FrameHdr;
#pragma pack(pop)
_Static_assert(sizeof(Caps) == 16 && sizeof(Select) == 16 && sizeof(Params) == 0xA0, "layout");
_Static_assert(sizeof(Reply) == 0xB8 && sizeof(HostInfo) == 0xFC, "layout");
_Static_assert(sizeof(Setting) == 0x20 && sizeof(FrameHdr) == 20, "layout");

#define KX(a, b) ((uint32_t)('K' | 'X' << 8 | (a) << 16 | (uint32_t)(b) << 24))
static IOUSBInterfaceInterface300 **intf;

static void die(const char *what, int code) { fprintf(stderr, "%s failed: 0x%08x\n", what, code); exit(1); }

static IOReturn control(BOOL in, uint8_t req, uint16_t value, void *buf, uint16_t len) {
    IOUSBDevRequestTO r = {in ? 0xC1 : 0x41, req, value, 0, len, buf, 0, 2000, 2000};
    IOReturn k = (*intf)->ControlRequestTO(intf, 0, &r);
    return k ? k : (r.wLenDone == len ? 0 : kIOReturnUnderrun);
}

static uint16_t crc16(const uint8_t *p, size_t n) {   // CRC-16/CCITT-FALSE
    uint16_t c = 0xFFFF;
    while (n--) { c ^= (uint16_t)(*p++ << 8); for (int i = 0; i < 8; i++) c = c & 0x8000 ? c << 1 ^ 0x1021 : c << 1; }
    return c;
}

static void openInterface(void) {
    NSMutableDictionary *m = CFBridgingRelease(IOServiceMatching("IOUSBHostInterface"));
    [m addEntriesFromDictionary:@{@"idVendor": @0xDEAD, @"idProduct": @0xA0, @"bInterfaceNumber": @0, @"bConfigurationValue": @1}];
    io_service_t s = IOServiceGetMatchingService(kIOMainPortDefault, (CFDictionaryRef)CFBridgingRetain(m));
    if (!s) die("find display", 0);
    IOCFPlugInInterface **plug; SInt32 score;
    IOReturn k = IOCreatePlugInInterfaceForService(s, kIOUSBInterfaceUserClientTypeID, kIOCFPlugInInterfaceID, &plug, &score);
    if (k) die("plugin", k);
    (*plug)->QueryInterface(plug, CFUUIDGetUUIDBytes(kIOUSBInterfaceInterfaceID300), (void **)&intf);
    if ((k = (*intf)->USBInterfaceOpen(intf))) die("open interface", k);
}

static uint8_t bulkOutPipe(void) {
    uint8_t n = 0; (*intf)->GetNumEndpoints(intf, &n);
    for (uint8_t i = 1; i <= n; i++) {
        uint8_t dir, num, type, iv; uint16_t mps;
        (*intf)->GetPipeProperties(intf, i, &dir, &num, &type, &mps, &iv);
        if (dir == kUSBOut && type == kUSBBulk) return i;
    }
    die("find bulk OUT", 0); return 0;
}

// The panel drops frames whose payload lacks this header. length includes its 16 bytes.
typedef struct __attribute__((packed)) { uint32_t magic, length; uint16_t x, y, width, height; } Region;   // magic "jgdr"
_Static_assert(sizeof(Region) == 16, "Region");

static NSData *encodedFrame;   // Region + JPEG
static void onEncoded(void *a, void *b, OSStatus st, VTEncodeInfoFlags f, CMSampleBufferRef sb) {
    encodedFrame = nil;
    if (st || !sb) { fprintf(stderr, "encode status %d\n", (int)st); return; }
    CMBlockBufferRef bb = CMSampleBufferGetDataBuffer(sb);
    size_t n = CMBlockBufferGetDataLength(bb);
    CMVideoDimensions dim = CMVideoFormatDescriptionGetDimensions(CMSampleBufferGetFormatDescription(sb));
    NSMutableData *d = [NSMutableData dataWithLength:sizeof(Region) + n];
    *(Region *)d.mutableBytes = (Region){0x7264676A, (uint32_t)d.length, 0, 0, dim.width, dim.height};
    CMBlockBufferCopyDataBytes(bb, 0, n, (char *)d.mutableBytes + sizeof(Region));
    encodedFrame = d;
}

static void draw(CVPixelBufferRef px, int w, int h, int frame) {   // corners: TL red, TR green, BL blue, BR white
    CVPixelBufferLockBaseAddress(px, 0);
    CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
    CGContextRef c = CGBitmapContextCreate(CVPixelBufferGetBaseAddress(px), w, h, 8, CVPixelBufferGetBytesPerRow(px), cs,
                                           kCGImageAlphaNoneSkipFirst | kCGBitmapByteOrder32Little);
    CGContextSetRGBFillColor(c, .12, .12, .14, 1); CGContextFillRect(c, CGRectMake(0, 0, w, h));
    CGContextSetRGBFillColor(c, 1, .6, 0, 1); CGContextFillRect(c, CGRectMake(frame * 8 % w, h / 2 - 40, 80, 80));
    int s = 100;
    CGContextSetRGBFillColor(c, 1, 0, 0, 1); CGContextFillRect(c, CGRectMake(0, h - s, s, s));
    CGContextSetRGBFillColor(c, 0, 1, 0, 1); CGContextFillRect(c, CGRectMake(w - s, h - s, s, s));
    CGContextSetRGBFillColor(c, 0, 0, 1, 1); CGContextFillRect(c, CGRectMake(0, 0, s, s));
    CGContextSetRGBFillColor(c, 1, 1, 1, 1); CGContextFillRect(c, CGRectMake(w - s, 0, s, s));
    CGContextRelease(c); CGColorSpaceRelease(cs);
    CVPixelBufferUnlockBaseAddress(px, 0);
}

int main(int argc, char **argv) { @autoreleasepool {
    double seconds = argc > 1 ? atof(argv[1]) : 10;
    IOReturn k;
    setvbuf(stdout, NULL, _IOLBF, 0);
    openInterface();

    Caps caps = {0};
    if ((k = control(YES, 0, 0, &caps, sizeof caps))) die("req 0 caps", k);
    if (caps.h.magic != KX('C', 'P') || caps.h.version != 6) die("caps magic/version", caps.h.version);
    printf("codecs supported: 0x%x\n", caps.deviceCodecs);
    if (!(caps.deviceCodecs & 2)) die("JPEG support", caps.deviceCodecs);

    Select sel = {{KX('S', 'L'), 6, sizeof sel}, 0x0F, 0x10, {0}};
    if ((k = control(NO, 1, 0, &sel, sizeof sel))) die("req 1 select", k);
    HostInfo hi = {{KX('H', 'I'), 6, sizeof hi}, 3, {0}, "v1.0.0-64-g61b1660", "v1.0.0-64-g61b1660", "JPEG / flyprobe"};
    if ((k = control(NO, 3, 0, &hi, sizeof hi))) die("req 3 host info", k);
    Reply r = {0};
    if ((k = control(YES, 2, 0, &r, sizeof r))) die("req 2 reply", k);
    if (r.h.magic != KX('H', 'R') || r.status != 1) die("handshake status", r.status);
    Params p = r.p;
    printf("handshake ok: %ux%u @ %u, codec 0x%02x quality %u pixfmt %u lz4 %u, max JPEG %u\n",
           p.width, p.height, p.fps, p.codec, p.quality, p.pixelFormat, p.lz4, p.maxJpeg);
    printf("params:"); for (int i = 0; i < (int)sizeof p; i++) printf("%s%02x", i % 32 ? " " : "\n  ", ((uint8_t *)&p)[i]); puts("");

    Setting st = {0};
    if ((k = control(YES, 4, 1, &st, sizeof st))) printf("brightness: unavailable (0x%08x)\n", k);
    else printf("brightness: state %u, values %d/%d, range %d..%d\n", st.state, st.a, st.b, st.min, st.max);
    if (seconds <= 0) { (*intf)->USBInterfaceClose(intf); return 0; }

    int w = p.width, h = p.height, fps = p.fps ? p.fps : 60;
    VTCompressionSessionRef vt;
    NSDictionary *attrs = @{(id)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_32BGRA), (id)kCVPixelBufferIOSurfacePropertiesKey: @{}};
    OSStatus os = VTCompressionSessionCreate(NULL, w, h, kCMVideoCodecType_JPEG, NULL, (__bridge CFDictionaryRef)attrs, NULL, onEncoded, NULL, &vt);
    if (os) die("VTCompressionSessionCreate", os);
    VTSessionSetProperty(vt, kVTCompressionPropertyKey_RealTime, kCFBooleanTrue);
    VTSessionSetProperty(vt, kVTCompressionPropertyKey_Quality, (__bridge CFNumberRef)@(p.quality / 100.0));
    CVPixelBufferRef px; CVPixelBufferCreate(NULL, w, h, kCVPixelFormatType_32BGRA, (__bridge CFDictionaryRef)attrs, &px);

    uint8_t pipe = bulkOutPipe();
    uint16_t seq = 0; size_t bytes = 0; int frames = 0; double worst = 0;
    CFAbsoluteTime t0 = CFAbsoluteTimeGetCurrent();
    while (CFAbsoluteTimeGetCurrent() - t0 < seconds) { @autoreleasepool {
        CFAbsoluteTime f0 = CFAbsoluteTimeGetCurrent();
        draw(px, w, h, frames);
        VTCompressionSessionEncodeFrame(vt, px, CMTimeMake(frames, fps), kCMTimeInvalid, NULL, NULL, NULL);
        VTCompressionSessionCompleteFrames(vt, kCMTimeInvalid);
        if (!encodedFrame || encodedFrame.length - sizeof(Region) > p.maxJpeg) die("encode", (int)encodedFrame.length);
        FrameHdr fh = {0xA1C62B01, (uint32_t)encodedFrame.length, ++seq, p.codec, p.quality, p.pixelFormat, p.lz4,
                       crc16(encodedFrame.bytes, encodedFrame.length), 0xA1C62B01};
        if ((k = (*intf)->WritePipeTO(intf, pipe, &fh, sizeof fh, 5000, 5000))) die("bulk header", k);
        for (size_t off = 0; off < encodedFrame.length; off += 0x40000)
            if ((k = (*intf)->WritePipeTO(intf, pipe, (void *)((char *)encodedFrame.bytes + off),
                                          (UInt32)MIN((size_t)0x40000, encodedFrame.length - off), 5000, 5000))) die("bulk payload", k);
        frames++; bytes += encodedFrame.length;
        double dt = CFAbsoluteTimeGetCurrent() - f0; worst = MAX(worst, dt);
        if (dt < 1.0 / fps) usleep((useconds_t)((1.0 / fps - dt) * 1e6));
    } }
    double el = CFAbsoluteTimeGetCurrent() - t0;
    printf("sent %d frames in %.1fs (%.1f fps), avg %zu KB, worst frame %.1f ms\n", frames, el, frames / el, bytes / MAX(frames, 1) / 1024, worst * 1000);
    (*intf)->USBInterfaceClose(intf);
    return 0;
} }
