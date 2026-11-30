//! macOS Vision framework OCR (`VNRecognizeTextRequest`).

use objc2::AnyThread as _;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
use objc2_vision::{
    VNImageOption, VNImageRequestHandler, VNRecognizeTextRequest, VNRequest,
    VNRequestTextRecognitionLevel,
};

pub(super) fn recognize_image_text(image_bytes: &[u8]) -> Option<String> {
    if image_bytes.is_empty() {
        return None;
    }
    objc2::rc::autoreleasepool(|_| {
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        request.setUsesLanguageCorrection(true);
        request.setAutomaticallyDetectsLanguage(true);

        let ns_data = NSData::with_bytes(image_bytes);
        let options: Retained<NSDictionary<VNImageOption, AnyObject>> = NSDictionary::new();
        let handler = VNImageRequestHandler::initWithData_options(
            VNImageRequestHandler::alloc(),
            &ns_data,
            &options,
        );

        let vn_req: Retained<VNRequest> = request.clone().into_super().into_super();
        let reqs = NSArray::from_retained_slice(&[vn_req]);
        if handler.performRequests_error(&reqs).is_err() {
            return None;
        }

        let results = request.results()?;
        let count = results.len();
        if count == 0 {
            return None;
        }
        let mut lines = Vec::with_capacity(count);
        for idx in 0..count {
            let obs = results.objectAtIndex(idx);
            let candidates = obs.topCandidates(1);
            if !candidates.is_empty() {
                let top: Retained<NSString> = candidates.objectAtIndex(0).string();
                let line = top.to_string();
                if !line.trim().is_empty() {
                    lines.push(line);
                }
            }
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    })
}
