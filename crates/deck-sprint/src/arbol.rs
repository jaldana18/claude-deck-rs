//! `npx` lanza `cmd` → `node` → `node`: matar solo al hijo directo dejaría el
//! servidor huérfano. El job los cierra a todos, también si la app se cae.

use std::io;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

pub struct Arbol(HANDLE);

// SAFETY: un HANDLE de job se puede usar y cerrar desde cualquier hilo.
unsafe impl Send for Arbol {}
unsafe impl Sync for Arbol {}

impl Arbol {
    pub fn de(pid: u32) -> io::Result<Arbol> {
        // SAFETY: los punteros apuntan a datos locales vivos durante cada
        // llamada, y los handles se comprueban antes de usarlos.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let arbol = Arbol(job);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of_val(&info) as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let proceso = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
            if proceso.is_null() {
                return Err(io::Error::last_os_error());
            }
            let bien = AssignProcessToJobObject(job, proceso);
            let error = io::Error::last_os_error();
            CloseHandle(proceso);
            if bien == 0 { Err(error) } else { Ok(arbol) }
        }
    }
}

impl Drop for Arbol {
    fn drop(&mut self) {
        // SAFETY: el handle es nuestro y se cierra una sola vez.
        unsafe { CloseHandle(self.0) };
    }
}
