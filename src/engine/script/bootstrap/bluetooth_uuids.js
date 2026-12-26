// The names that the Bluetooth SIG gave to services, characteristics and descriptors, and their
// UUIDs. The lists are those of the public registry on 2026-12-26.
// https://github.com/WebBluetoothCG/registries and
// https://webbluetoothcg.github.io/web-bluetooth/#bluetoothuuid-interface
globalThis.__bluetoothUuids = (() => {
    'use strict';
    const table = text => new Map(text.trim().split(/\s*,\s*/).map(entry => {
        const [name, alias] = entry.split(' ');
        return [name, parseInt(alias, 16)];
    }));
    const services = table(`
        generic_access 1800, generic_attribute 1801, immediate_alert 1802, link_loss 1803,
        tx_power 1804, current_time 1805, reference_time_update 1806, next_dst_change 1807,
        glucose 1808, health_thermometer 1809, device_information 180a, heart_rate 180d,
        phone_alert_status 180e, battery_service 180f, blood_pressure 1810,
        alert_notification 1811, human_interface_device 1812, scan_parameters 1813,
        running_speed_and_cadence 1814, automation_io 1815, cycling_speed_and_cadence 1816,
        cycling_power 1818, location_and_navigation 1819, environmental_sensing 181a,
        body_composition 181b, user_data 181c, weight_scale 181d, bond_management 181e,
        continuous_glucose_monitoring 181f, internet_protocol_support 1820,
        indoor_positioning 1821, pulse_oximeter 1822, http_proxy 1823, transport_discovery 1824,
        object_transfer 1825, fitness_machine 1826, mesh_provisioning 1827, mesh_proxy 1828,
        reconnection_configuration 1829`);
    const characteristics = table(`
        gap.device_name 2a00, gap.appearance 2a01, gap.peripheral_privacy_flag 2a02,
        gap.reconnection_address 2a03, gap.peripheral_preferred_connection_parameters 2a04,
        gatt.service_changed 2a05, alert_level 2a06, tx_power_level 2a07, date_time 2a08,
        day_of_week 2a09, day_date_time 2a0a, exact_time_100 2a0b, exact_time_256 2a0c,
        dst_offset 2a0d, time_zone 2a0e, local_time_information 2a0f, secondary_time_zone 2a10,
        time_with_dst 2a11, time_accuracy 2a12, time_source 2a13, reference_time_information 2a14,
        time_broadcast 2a15, time_update_control_point 2a16, time_update_state 2a17,
        glucose_measurement 2a18, battery_level 2a19, battery_power_state 2a1a,
        battery_level_state 2a1b, temperature_measurement 2a1c, temperature_type 2a1d,
        intermediate_temperature 2a1e, temperature_celsius 2a1f, temperature_fahrenheit 2a20,
        measurement_interval 2a21, boot_keyboard_input_report 2a22, system_id 2a23,
        model_number_string 2a24, serial_number_string 2a25, firmware_revision_string 2a26,
        hardware_revision_string 2a27, software_revision_string 2a28,
        manufacturer_name_string 2a29, ieee_11073-20601_regulatory_certification_data_list 2a2a,
        current_time 2a2b, magnetic_declination 2a2c, position_2d 2a2f, position_3d 2a30,
        scan_refresh 2a31, boot_keyboard_output_report 2a32, boot_mouse_input_report 2a33,
        glucose_measurement_context 2a34, blood_pressure_measurement 2a35,
        intermediate_cuff_pressure 2a36, heart_rate_measurement 2a37, body_sensor_location 2a38,
        heart_rate_control_point 2a39, removable 2a3a, service_required 2a3b,
        scientific_temperature_celsius 2a3c, string 2a3d, network_availability 2a3e,
        alert_status 2a3f, ringer_control_point 2a40, ringer_setting 2a41,
        alert_category_id_bit_mask 2a42, alert_category_id 2a43,
        alert_notification_control_point 2a44, unread_alert_status 2a45, new_alert 2a46,
        supported_new_alert_category 2a47, supported_unread_alert_category 2a48,
        blood_pressure_feature 2a49, hid_information 2a4a, report_map 2a4b, hid_control_point 2a4c,
        report 2a4d, protocol_mode 2a4e, scan_interval_window 2a4f, pnp_id 2a50,
        glucose_feature 2a51, record_access_control_point 2a52, rsc_measurement 2a53,
        rsc_feature 2a54, sc_control_point 2a55, digital 2a56, digital_output 2a57, analog 2a58,
        analog_output 2a59, aggregate 2a5a, csc_measurement 2a5b, csc_feature 2a5c,
        sensor_location 2a5d, plx_spot_check_measurement 2a5e, plx_continuous_measurement 2a5f,
        plx_features 2a60, pulse_oximetry_control_point 2a62, cycling_power_measurement 2a63,
        cycling_power_vector 2a64, cycling_power_feature 2a65, cycling_power_control_point 2a66,
        location_and_speed 2a67, navigation 2a68, position_quality 2a69, ln_feature 2a6a,
        ln_control_point 2a6b, elevation 2a6c, pressure 2a6d, temperature 2a6e, humidity 2a6f,
        true_wind_speed 2a70, true_wind_direction 2a71, apparent_wind_speed 2a72,
        apparent_wind_direction 2a73, gust_factor 2a74, pollen_concentration 2a75, uv_index 2a76,
        irradiance 2a77, rainfall 2a78, wind_chill 2a79, heat_index 2a7a, dew_point 2a7b,
        descriptor_value_changed 2a7d, aerobic_heart_rate_lower_limit 2a7e, aerobic_threshold 2a7f,
        age 2a80, anaerobic_heart_rate_lower_limit 2a81, anaerobic_heart_rate_upper_limit 2a82,
        anaerobic_threshold 2a83, aerobic_heart_rate_upper_limit 2a84, date_of_birth 2a85,
        date_of_threshold_assessment 2a86, email_address 2a87,
        fat_burn_heart_rate_lower_limit 2a88, fat_burn_heart_rate_upper_limit 2a89,
        first_name 2a8a, five_zone_heart_rate_limits 2a8b, gender 2a8c, heart_rate_max 2a8d,
        height 2a8e, hip_circumference 2a8f, last_name 2a90, maximum_recommended_heart_rate 2a91,
        resting_heart_rate 2a92, sport_type_for_aerobic_and_anaerobic_thresholds 2a93,
        three_zone_heart_rate_limits 2a94, two_zone_heart_rate_limit 2a95, vo2_max 2a96,
        waist_circumference 2a97, weight 2a98, database_change_increment 2a99, user_index 2a9a,
        body_composition_feature 2a9b, body_composition_measurement 2a9c, weight_measurement 2a9d,
        weight_scale_feature 2a9e, user_control_point 2a9f, magnetic_flux_density_2D 2aa0,
        magnetic_flux_density_3D 2aa1, language 2aa2, barometric_pressure_trend 2aa3,
        bond_management_control_point 2aa4, bond_management_feature 2aa5,
        gap.central_address_resolution_support 2aa6, cgm_measurement 2aa7, cgm_feature 2aa8,
        cgm_status 2aa9, cgm_session_start_time 2aaa, cgm_session_run_time 2aab,
        cgm_specific_ops_control_point 2aac, indoor_positioning_configuration 2aad, latitude 2aae,
        longitude 2aaf, local_north_coordinate 2ab0, local_east_coordinate.xml 2ab1,
        floor_number 2ab2, altitude 2ab3, uncertainty 2ab4, location_name 2ab5, uri 2ab6,
        http_headers 2ab7, http_status_code 2ab8, http_entity_body 2ab9, http_control_point 2aba,
        https_security 2abb, tds_control_point 2abc, ots_feature 2abd, object_name 2abe,
        object_type 2abf, object_size 2ac0, object_first_created 2ac1, object_last_modified 2ac2,
        object_id 2ac3, object_properties 2ac4, object_action_control_point 2ac5,
        object_list_control_point 2ac6, object_list_filter 2ac7, object_changed 2ac8,
        resolvable_private_address_only 2ac9, fitness_machine_feature 2acc, treadmill_data 2acd,
        cross_trainer_data 2ace, step_climber_data 2acf, stair_climber_data 2ad0, rower_data 2ad1,
        indoor_bike_data 2ad2, training_status 2ad3, supported_speed_range 2ad4,
        supported_inclination_range 2ad5, supported_resistance_level_range 2ad6,
        supported_heart_rate_range 2ad7, supported_power_range 2ad8,
        fitness_machine_control_point 2ad9, fitness_machine_status 2ada, date_utc 2aed`);
    const descriptors = table(`
        gatt.characteristic_extended_properties 2900, gatt.characteristic_user_description 2901,
        gatt.client_characteristic_configuration 2902,
        gatt.server_characteristic_configuration 2903,
        gatt.characteristic_presentation_format 2904, gatt.characteristic_aggregate_format 2905,
        valid_range 2906, external_report_reference 2907, report_reference 2908,
        number_of_digitals 2909, value_trigger_setting 290a, es_configuration 290b,
        es_measurement 290c, es_trigger_setting 290d, time_trigger_setting 290e`);

    const VALID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
    const canonical = alias =>
        `${(Number(alias) >>> 0).toString(16).padStart(8, '0')}-0000-1000-8000-00805f9b34fb`;
    const resolver = (names, method, kind) => name => {
        if (typeof name === 'number') return canonical(name);
        name = String(name);
        if (VALID.test(name)) return name;
        if (names.has(name)) return canonical(names.get(name));
        throw new TypeError(`Failed to execute '${method}' on 'BluetoothUUID': Invalid ${kind} name: '${
            name}'. It must be a valid UUID alias (e.g. 0x1234), UUID (lowercase hex characters) or a known name.`);
    };
    const uuids = {
        service: resolver(services, 'getService', 'Service'),
        characteristic: resolver(characteristics, 'getCharacteristic', 'Characteristic'),
        descriptor: resolver(descriptors, 'getDescriptor', 'Descriptor')
    };
    class BluetoothUUID {
        constructor() { throw new TypeError('Illegal constructor'); }
        static getService(name) { return uuids.service(name); }
        static getCharacteristic(name) { return uuids.characteristic(name); }
        static getDescriptor(name) { return uuids.descriptor(name); }
        static canonicalUUID(alias) { return canonical(alias); }
    }
    return {uuids, BluetoothUUID};
})();
