//! Control-plane submission, with independently typed S3 input and output.
use serde::Serialize;
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Submission<'a> {
    pub job_name: &'a str,
    pub model_id: &'a str,
    pub role_arn: &'a str,
    pub model_invocation_type: super::Invocation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_request_token: Option<&'a str>,
    pub input_data_config: Input<'a>,
    pub output_data_config: Output<'a>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Input<'a> {
    pub s3_input_data_config: Source<'a>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Output<'a> {
    pub s3_output_data_config: Target<'a>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Source<'a> {
    pub s3_uri: &'a str,
    pub s3_input_format: &'a str,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Target<'a> {
    pub s3_uri: &'a str,
}
