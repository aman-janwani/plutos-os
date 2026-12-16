// The bridge for ApprovalKey.swift: exposes it to JS as NativeModules.ApprovalKey.
#import <React/RCTBridgeModule.h>

@interface RCT_EXTERN_MODULE(ApprovalKey, NSObject)

RCT_EXTERN_METHOD(create:(RCTPromiseResolveBlock)resolve reject:(RCTPromiseRejectBlock)reject)
RCT_EXTERN_METHOD(sign:(NSString *)message
                  reason:(NSString *)reason
                  resolve:(RCTPromiseResolveBlock)resolve
                  reject:(RCTPromiseRejectBlock)reject)
RCT_EXTERN_METHOD(remove:(RCTPromiseResolveBlock)resolve reject:(RCTPromiseRejectBlock)reject)

@end
