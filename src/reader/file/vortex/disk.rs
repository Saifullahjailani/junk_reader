use std::fs::File;
use std::sync::Arc;

use ::vortex::array::buffer::BufferHandle;
use ::vortex::buffer::{Alignment, ByteBufferMut};
use ::vortex::error::VortexResult;
use ::vortex::io::VortexReadAt;
use ::vortex::io::std_file::read_exact_at;
use futures::future::{BoxFuture, FutureExt, ready};

/// Gives the library the parts of a file that it asks for. Its own way starts
/// threads, and they stop working in programs that fork, such as Celery.
#[derive(Clone)]
pub struct Disk(pub Arc<File>);

impl VortexReadAt for Disk {
    fn concurrency(&self) -> usize {
        1
    }

    fn size(&self) -> BoxFuture<'static, VortexResult<u64>> {
        let size = self.0.metadata().map(|metadata| metadata.len());
        ready(size.map_err(Into::into)).boxed()
    }

    fn read_at(
        &self,
        offset: u64,
        length: usize,
        alignment: Alignment,
    ) -> BoxFuture<'static, VortexResult<BufferHandle>> {
        let file = self.0.clone();
        async move {
            let mut buffer = ByteBufferMut::zeroed_aligned(length, alignment);
            read_exact_at(&file, buffer.as_mut_slice(), offset)?;
            Ok(BufferHandle::new_host(buffer.freeze()))
        }
        .boxed()
    }
}
