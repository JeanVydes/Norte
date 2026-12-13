//! Bounded page consumption with protocol-owned cursors.
use super::{BatchPage, Error, FileBatch, HttpMethod, HttpRequest, Result};
impl FileBatch {
    pub(crate) async fn page(&self, after: Option<&str>, limit: u8) -> Result<BatchPage> {
        if !(1..=100).contains(&limit) {
            return Err(Error::InvalidInput(
                "batch page size must be 1..=100".into(),
            ));
        }
        let req = HttpRequest::on(self.binding.profile(), HttpMethod::Get, self.collection())?;
        let mut url = req.url().clone();
        for (key, value) in self.protocol.page_query(after, limit)? {
            url.query_pairs_mut().append_pair(key, &value);
        }
        let data = self.read(req.with_url(url.as_str())?).await?;
        let (rows, next) = self.protocol.page(&data, after, limit)?;
        if rows.len() > usize::from(limit) {
            return Err(Error::Codec("too many jobs in page".into()));
        }
        let jobs = rows
            .into_iter()
            .map(|v| self.snapshot(v))
            .collect::<Result<Vec<_>>>()?;
        Ok(BatchPage { jobs, next })
    }
}
