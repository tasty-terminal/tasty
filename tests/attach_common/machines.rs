use super::*;
use common::TastyInstance;
use tasty_machines::Link;

/// 머신 통로는 실행 중인 인스턴스의 예산 한도와 지금 쓰는 양을 읽는다.
#[test]
fn a_link_reads_the_limit_and_use_of_a_running_instance() {
    let server = TastyInstance::spawn();
    server.call("agent.budget_set", json!({"cpu":"4","memory":"2Gi"}));
    server.call(
        "agent.budget_reserve",
        json!({"cpu":"1","holder":"machines-test","ttl_ms":60000}),
    );
    let _home = tasty_test_support::IsolatedHome::new();
    let _published = tasty_ipc::connection_record::read_record(&server.connection_record_path())
        .unwrap()
        .publish(&tasty_ipc::connection_record::record_path_for(
            &tasty_ipc::port_file::port_file_path().unwrap(),
        ))
        .unwrap();
    let link = Link::loopback(server.port());
    let capacity = link.capacity().expect("capacity");
    assert_eq!(capacity.limit.cpu_millis, Some(4000));
    assert_eq!(capacity.limit.memory_mib, Some(2048));
    assert_eq!(
        capacity.used.cpu_millis + capacity.direct.cpu_millis,
        1000,
        "{capacity:?}"
    );
    // 통로는 그 인스턴스의 다른 메서드도 그대로 부른다.
    let list = link
        .call("workspace.list", json!({}))
        .expect("workspace.list");
    assert!(list.is_array(), "{list}");
}
